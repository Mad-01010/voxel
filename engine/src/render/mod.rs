pub mod crack;
pub mod depth;
pub mod frustum;
pub mod items;
pub mod mipmaps;
pub mod outline;
pub mod particle_texture;
pub mod particles;
pub mod precipitation;
pub mod sky;
pub mod text;
pub mod texture;
pub mod texture_assets;
pub mod ui;
pub mod vertex;

use std::{collections::HashMap, sync::Arc};

use cgmath::SquareMatrix;
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::{
    meshing::mesh::{MeshData, quad_indices},
    render::crack::CrackRenderer,
    render::depth::{DEPTH_FORMAT, DepthTexture},
    render::items::{ItemDraw, ItemRenderer, hud_icons},
    render::outline::OutlineRenderer,
    render::particles::ParticleRenderer,
    render::precipitation::PrecipitationRenderer,
    render::sky::SkyRenderer,
    render::text::{Label, TextRenderer},
    render::ui::UiRenderer,
    render::vertex::Vertex,
    ui::{count_vertices, hud_vertices, status, tooltip},
    world::chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, ChunkPos},
    world::snapshot::{FogSnapshot, FrameSnapshot, GpuStats, MeshUpdate},
    world::visibility::{SECTION_HEIGHT, SECTIONS, SectionPos},
};

/// Converts a projection matrix from OpenGL's depth range to wgpu's reverse-Z range.
///
/// `cgmath` builds projections for OpenGL, where clip-space depth runs from -1 (near) to
/// 1 (far). wgpu uses 0 to 1; mapping near to 1 and far to 0 (`z' = -0.5 * z + 0.5 * w`)
/// puts float32's dense exponent precision far from the camera, where thin offsets like
/// morning glory's 0.05 px would otherwise lose depth separation past ~50 blocks.
#[rustfmt::skip]
const OPENGL_TO_WGPU: cgmath::Matrix4<f32> = cgmath::Matrix4::new(
    1.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, -0.5, 0.0,
    0.0, 0.0, 0.5, 1.0,
);

/// The camera data as the shader reads it: one matrix, laid out for the GPU.
#[repr(C)]
#[derive(Debug, Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct CameraUniform {
    /// World space to clip space, in wgpu's depth range.
    view_proj: [[f32; 4]; 4],
    /// x = daylight (0 = night, 1 = noon), y = fog start, z = fog end, w = time of year
    /// (0 to 1, from the start of January), for leaf colours.
    sky: [f32; 4],
    /// xyz: the camera's position in the world. w: seconds since the renderer started,
    /// wrapped at [`CLOCK_WRAP`], for animation (water's frames).
    eye: [f32; 4],
    /// rgb: the colour distant terrain fades to. w: how warm the time of year is in the north,
    /// -1 to 1, for the climate's colours.
    fog_colour: [f32; 4],
    /// The same as `view_proj`, but for positions relative to the camera (`position -
    /// eye`): the translation is taken out, in f64 on the CPU. Block geometry uses this one:
    /// a far-out vertex's world position is large, and multiplying it by a matrix with a
    /// large translation loses more than the 0.003 blocks that keep morning glory's layers
    /// apart, so they flickered.
    relative_view_proj: [[f32; 4]; 4],
}

impl CameraUniform {
    /// The camera for the hotbar's icons: it counts in screen pixels from the bottom left,
    /// +z towards the player, in full daylight with no fog.
    ///
    /// * `screen`: The window size in pixels, as (width, height).
    /// * `time_of_year`, `warmth_of_year`: For the colours of leaves and grass.
    fn for_icons(screen: (u32, u32), time_of_year: f32, warmth_of_year: f32) -> Self {
        let (w, h) = (screen.0 as f32, screen.1 as f32);
        // Depth is reverse-Z, as everywhere: nearer is bigger, and 0 to 1 is in view.
        let pixels = [
            [2.0 / w, 0.0, 0.0, 0.0],
            [0.0, 2.0 / h, 0.0, 0.0],
            [0.0, 0.0, 1.0 / 2000.0, 0.0],
            [-1.0, -1.0, 0.5, 1.0],
        ];
        Self {
            view_proj: pixels,
            relative_view_proj: pixels,
            sky: [1.0, 1.0e9, 2.0e9, time_of_year],
            eye: [0.0; 4],
            fog_colour: [0.0, 0.0, 0.0, warmth_of_year],
        }
    }
}

/// Where the shader's clock wraps back to 0, in seconds. A float keeps fewer fractions
/// of a second the bigger it gets, so the clock is kept small. Anything animated by it
/// must come back to where it started after this long, so the wrap doesn't show: both
/// water animations run a whole number of loops in it (a texture test checks).
const CLOCK_WRAP: f64 = 1024.0;

impl CameraUniform {
    /// Builds the uniform from the game's matrix, applying [`OPENGL_TO_WGPU`].
    ///
    /// * `view_proj`: The camera's view-projection matrix, in OpenGL conventions.
    /// * `daylight`: How much sky light reaches the ground, 0.0 to 1.0.
    /// * `time_of_year`: From 0 (the start of January) to 1.
    /// * `warmth_of_year`: From -1 (January) to 1 (July).
    /// * `clock`: Seconds since the renderer started, any size: it's wrapped here.
    fn from_view_proj(
        view_proj: cgmath::Matrix4<f32>,
        eye: [f32; 3],
        daylight: f32,
        fog: &FogSnapshot,
        time_of_year: f32,
        warmth_of_year: f32,
        clock: f64,
    ) -> Self {
        let full = OPENGL_TO_WGPU * view_proj;
        // full * translate(eye), in f64: it maps `position - eye` to what `full` maps `position` to.
        let to_f64 = |m: cgmath::Matrix4<f32>| m.cast::<f64>().unwrap_or_else(|| unreachable!());
        let relative = to_f64(full)
            * cgmath::Matrix4::from_translation(cgmath::Vector3::new(
                eye[0] as f64,
                eye[1] as f64,
                eye[2] as f64,
            ));
        Self {
            view_proj: full.into(),
            relative_view_proj: relative
                .cast::<f32>()
                .unwrap_or_else(|| unreachable!())
                .into(),
            sky: [daylight, fog.start, fog.end, time_of_year],
            eye: [eye[0], eye[1], eye[2], clock.rem_euclid(CLOCK_WRAP) as f32],
            fog_colour: [fog.colour[0], fog.colour[1], fog.colour[2], warmth_of_year],
        }
    }
}

/// Where a chunk sits in the world, as the shader reads it.
///
/// Chunk meshes are stored in chunk-local coordinates, and the vertex shader adds
/// this to put them in place.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ChunkUniform {
    /// The chunk's minimum corner in world coordinates. The fourth value is unused:
    /// uniform data is padded to four floats.
    origin: [f32; 4],
}

/// One mesh's buffer on the GPU. It has no index buffer of its own: every mesh is
/// drawn with the renderer's shared [`QuadIndices`].
struct GpuBuffers {
    /// The mesh's vertices, four per quad.
    vertex_buffer: wgpu::Buffer,
    /// How many quads to draw.
    quad_count: u32,
}

/// The one index buffer every chunk mesh is drawn with: each quad's two triangles, for
/// as many quads as the biggest mesh so far has. Every quad is cut the same way (see
/// `mesh::QUAD_INDICES`), so one buffer serves them all; it grows when a mesh needs
/// more.
struct QuadIndices {
    buffer: wgpu::Buffer,
    /// How many quads it covers.
    capacity: u32,
}

impl QuadIndices {
    /// A buffer for `capacity` quads.
    fn new(device: &wgpu::Device, capacity: u32) -> Self {
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Shared Quad Index Buffer"),
            contents: bytemuck::cast_slice(&quad_indices(capacity)),
            usage: wgpu::BufferUsages::INDEX,
        });
        Self { buffer, capacity }
    }
}

/// How many quads the shared index buffer starts out covering: enough for most chunks
/// (1.5 MB). Doubled whenever a mesh needs more.
const INITIAL_QUAD_CAPACITY: u32 = 1 << 16;

/// One section's meshes, uploaded to the GPU. At least one of the two parts is there:
/// a section with neither isn't stored at all.
struct GpuSection {
    /// Solid and cutout geometry, drawn in the main pass.
    opaque: Option<GpuBuffers>,
    /// Translucent geometry, drawn blended after everything opaque.
    translucent: Option<GpuBuffers>,
}

impl GpuSection {
    /// How many bytes its vertex buffers take.
    fn bytes(&self) -> u64 {
        [&self.opaque, &self.translucent]
            .into_iter()
            .flatten()
            .map(|b| b.vertex_buffer.size())
            .sum()
    }
}

/// The sections of one chunk that are on the GPU, and where the chunk is. At least one
/// section is there: a chunk with none isn't stored at all.
///
/// The sections' vertices are in the chunk's coordinates (y 0 to 383), so they all
/// share the chunk's origin.
struct GpuChunk {
    /// Binds this chunk's [`ChunkUniform`], so its sections are drawn in the right
    /// place.
    origin_bind_group: wgpu::BindGroup,
    /// Each section's meshes, bottom first, `None` where it has none.
    sections: [Option<GpuSection>; SECTIONS],
}

/// Builds a pipeline for chunk meshes. The opaque and translucent pipelines share
/// everything (shader, layouts, vertex format) except three settings:
///
/// | setting       | opaque      | translucent                                   |
/// |---------------|-------------|-----------------------------------------------|
/// | blending      | replace     | alpha blend over what's already drawn         |
/// | depth writes  | on          | off, so one water face doesn't hide another   |
/// | culling       | back faces  | none, so the water's surface shows from below |
///
/// Both still depth-test against the opaque geometry, so water behind a hill stays
/// hidden.
fn chunk_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    translucent: bool,
) -> wgpu::RenderPipeline {
    let blend = if translucent {
        wgpu::BlendState::ALPHA_BLENDING
    } else {
        wgpu::BlendState {
            color: wgpu::BlendComponent::REPLACE,
            alpha: wgpu::BlendComponent::REPLACE,
        }
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if translucent {
            "Translucent Chunk Pipeline"
        } else {
            "Chunk Pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(Vertex::layout())],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: if translucent {
                None
            } else {
                Some(wgpu::Face::Back)
            },
            polygon_mode: wgpu::PolygonMode::Fill,
            unclipped_depth: false,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(!translucent),
            // Reverse-Z: nearer geometry has a larger depth value (1 = near, 0 = far).
            depth_compare: Some(wgpu::CompareFunction::Greater),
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
    })
}

/// The order to draw translucent sections in: farthest from the eye first, so each
/// layer of water blends over what's behind it.
///
/// Sorted by the distance to each section's centre. That's not exact (two sections'
/// water can interleave), but water doesn't draw faces against water, so you rarely
/// look through more than one surface and the error doesn't show.
///
/// * `sections`: The sections with translucent geometry to draw.
/// * `eye`: The camera's position, in world coordinates.
fn back_to_front(mut sections: Vec<SectionPos>, eye: [f32; 3]) -> Vec<SectionPos> {
    let size = [CHUNK_X as f32, SECTION_HEIGHT as f32, CHUNK_Z as f32];
    let dist2 = |pos: &SectionPos| -> f32 {
        (0..3)
            .map(|i| (pos[i] as f32 * size[i] + size[i] / 2.0 - eye[i]).powi(2))
            .sum()
    };
    sections.sort_by(|a, b| dist2(b).total_cmp(&dist2(a)));
    sections
}

/// The chunk a section is in.
///
/// * `pos`: The section.
fn chunk_of(pos: SectionPos) -> ChunkPos {
    [pos[0], 0, pos[2]]
}

/// Draws the world: owns the GPU device, the surface it presents to, and everything
/// uploaded for drawing. It only sees plain data (a [`FrameSnapshot`] and mesh
/// updates) and knows nothing about the game.
pub struct Renderer {
    /// What frames are presented to: the window's drawable area.
    surface: wgpu::Surface<'static>,
    /// The GPU device, used to create resources.
    device: wgpu::Device,
    /// The command queue, used to submit work and write buffers.
    queue: wgpu::Queue,
    /// The surface's current configuration (size, format, present mode).
    config: wgpu::SurfaceConfiguration,
    /// The pipeline that draws chunks' opaque meshes.
    pipeline: wgpu::RenderPipeline,
    /// The pipeline that draws chunks' translucent meshes, blended, after the opaque ones.
    translucent_pipeline: wgpu::RenderPipeline,
    /// The uploaded sections of every chunk that has some.
    meshes: HashMap<ChunkPos, GpuChunk>,
    /// The bytes of every vertex buffer in `meshes`, kept up to date as sections come
    /// and go.
    mesh_bytes: u64,
    /// The camera uniform, rewritten every frame.
    camera_buffer: wgpu::Buffer,
    /// Binds the camera uniform (group 0).
    camera_bind_group: wgpu::BindGroup,
    /// Binds the block texture array and its sampler (group 2).
    texture_bind_group: wgpu::BindGroup,
    /// The index buffer every chunk mesh is drawn with.
    quad_indices: QuadIndices,
    /// The depth buffer, the same size as the surface.
    depth_texture: DepthTexture,
    /// The layout of the per-chunk origin bind group (group 1), needed whenever a
    /// mesh is uploaded.
    chunk_bind_group_layout: wgpu::BindGroupLayout,
    /// Draws the wireframe around the targeted block.
    outline: OutlineRenderer,
    /// Draws the cracks on the block being broken.
    crack: CrackRenderer,
    items: ItemRenderer,
    /// The hotbar's icons, and the camera that looks at them.
    icons: ItemRenderer,
    icon_camera: wgpu::Buffer,
    icon_camera_bind_group: wgpu::BindGroup,
    /// Draws falling rain and snow.
    precipitation: PrecipitationRenderer,
    /// Draws the particles.
    particles: ParticleRenderer,
    /// Draw the sky.
    sky: SkyRenderer,
    /// Draw the UI.
    ui: UiRenderer,
    /// Draws the debug screen's text over everything else.
    text: TextRenderer,
    /// When the renderer started: the shader's clock counts from here.
    started: std::time::Instant,
}

/// Why a frame couldn't be drawn, when the renderer can't carry on by itself.
#[derive(Debug)]
pub enum RenderError {
    /// The surface was lost and can't be recovered by reconfiguring it.
    SurfaceLost,
}

impl Renderer {
    /// Sets up the GPU: surface, device, textures, pipelines and the depth buffer.
    ///
    /// Picks an sRGB surface format if there is one, vsync (`Fifo`, the one present
    /// mode every platform supports), and uploads every block texture with its full
    /// mip chain.
    ///
    /// * `window`: The window to draw into.
    ///
    /// Returns the renderer, or an error if the surface, adapter or device can't be
    /// created or the textures can't be loaded.
    pub async fn new(window: Arc<Window>) -> Result<Self, Box<dyn std::error::Error>> {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            flags: Default::default(),
            memory_budget_thresholds: Default::default(),
            backend_options: Default::default(),
            display: None,
        });
        let surface = instance.create_surface(window.clone())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: true,
            })
            .await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: None,
                required_features: wgpu::Features::default(),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                required_limits: wgpu::Limits {
                    max_texture_array_layers: adapter.limits().max_texture_array_layers,
                    ..wgpu::Limits::default()
                },
                memory_hints: Default::default(),
                trace: wgpu::Trace::Off,
            })
            .await?;
        let surface_caps = surface.get_capabilities(&adapter);
        let surface_format = surface_caps
            .formats
            .iter()
            .find(|f| f.is_srgb())
            .copied()
            .unwrap_or(surface_caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            // Configuring a surface at 0x0 is an error, so never start below 1.
            width: size.width.max(1),
            height: size.height.max(1),
            // Fifo (vsync) is the one present mode every platform must support.
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };

        let depth_texture = DepthTexture::new(&device, size.width, size.height);

        // Placeholder contents: overwritten at the start of every render().
        let camera_uniform = CameraUniform::from_view_proj(
            cgmath::Matrix4::identity(),
            [0.0; 3],
            1.0,
            &FogSnapshot {
                submerged: false,
                colour: [0.0; 3],
                start: 0.0,
                end: 1.0,
            },
            0.5,
            1.0,
            0.0,
        );
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Camera Buffer"),
            contents: bytemuck::bytes_of(&camera_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let camera_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
                label: Some("camera_bind_group_layout"),
            });

        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &camera_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
            label: Some("camera_bind_group"),
        });

        let chunk_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
                label: Some("chunk_bind_group_layout"),
            });

        let texture_data = texture_assets::load_all()?;
        let texture_array = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Block Texture Array"),
            size: wgpu::Extent3d {
                width: texture_data.size,
                height: texture_data.size,
                depth_or_array_layers: texture_data.count,
            },
            mip_level_count: texture_data.mip_levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // The bytes are one layer after another, each with its mip levels largest
        // first, so a single running offset walks them in order.
        let mut offset = 0usize;
        for layer in 0..texture_data.count {
            for level in 0..texture_data.mip_levels {
                let side = (texture_data.size >> level).max(1);
                let level_len = (side * side * 4) as usize;

                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture_array,
                        mip_level: level,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: layer,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    &texture_data.bytes[offset..offset + level_len],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(side * 4),
                        rows_per_image: Some(side),
                    },
                    wgpu::Extent3d {
                        width: side,
                        height: side,
                        depth_or_array_layers: 1,
                    },
                );
                offset += level_len;
            }
        }
        let texture_view = texture_array.create_view(&wgpu::TextureViewDescriptor {
            label: Some("Block Texture Array View"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        let texture_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Block Texture Sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        // TFC's colour maps: one 256x256 layer each, no mip levels, read pixel by
        // pixel in the shader (textureLoad), so they need no sampler.
        let colour_map_data = texture_assets::load_colour_maps()?;
        let colour_map_size = wgpu::Extent3d {
            width: colour_map_data.size,
            height: colour_map_data.size,
            depth_or_array_layers: colour_map_data.count,
        };
        let colour_maps = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Colour Map Array"),
            size: colour_map_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // The layers are one after another, so one copy writes them all.
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &colour_maps,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &colour_map_data.bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(colour_map_data.size * 4),
                rows_per_image: Some(colour_map_data.size),
            },
            colour_map_size,
        );
        let colour_map_view = colour_maps.create_view(&wgpu::TextureViewDescriptor {
            label: Some("Colour Map Array View"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        let texture_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Texture Bind Group Layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    // The colour maps. The UI shares this layout and ignores it.
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });

        let texture_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Texture Bind Group"),
            layout: &texture_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&texture_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&colour_map_view),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/block.wgsl").into()),
        });

        let render_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Render Pipeline create_pipeline_layout"),
                bind_group_layouts: &[
                    Some(&camera_bind_group_layout),
                    Some(&chunk_bind_group_layout),
                    Some(&texture_bind_group_layout),
                ],
                immediate_size: 0,
            });

        let render_pipeline = chunk_pipeline(
            &device,
            &render_pipeline_layout,
            &shader,
            config.format,
            false,
        );
        let translucent_pipeline = chunk_pipeline(
            &device,
            &render_pipeline_layout,
            &shader,
            config.format,
            true,
        );

        let outline = OutlineRenderer::new(
            &device,
            &camera_bind_group_layout,
            config.format,
            texture_data.opaque_bounds(),
        );
        let crack = CrackRenderer::new(
            &device,
            &queue,
            &camera_bind_group_layout,
            config.format,
            &texture_view,
        );
        let item_renderer = || {
            ItemRenderer::new(
                &device,
                &camera_bind_group_layout,
                &chunk_bind_group_layout,
                &texture_bind_group_layout,
                config.format,
            )
        };
        let (items, icons) = (item_renderer(), item_renderer());
        let icon_camera = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Icon Camera Buffer"),
            contents: bytemuck::bytes_of(&CameraUniform::for_icons((1, 1), 0.0, 0.0)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let icon_camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Icon Camera Bind Group"),
            layout: &camera_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: icon_camera.as_entire_binding(),
            }],
        });
        let precipitation =
            PrecipitationRenderer::new(&device, &queue, &camera_bind_group_layout, config.format);
        let particles = ParticleRenderer::new(
            &device,
            &queue,
            &camera_bind_group_layout,
            &texture_bind_group_layout,
            config.format,
        );
        let sky = SkyRenderer::new(&device, &queue, config.format);
        let ui = UiRenderer::new(&device, &texture_bind_group_layout, config.format);
        let text = TextRenderer::new(&device, &queue, config.format);

        // Before `Self { .. }`, which moves `device` in: fields are built in the order
        // they're written, so `&device` there would come after the move.
        let quad_indices = QuadIndices::new(&device, INITIAL_QUAD_CAPACITY);

        surface.configure(&device, &config);
        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline: render_pipeline,
            translucent_pipeline,
            quad_indices,
            meshes: HashMap::new(),
            mesh_bytes: 0,
            camera_buffer,
            camera_bind_group,
            texture_bind_group,
            depth_texture,
            chunk_bind_group_layout,
            outline,
            crack,
            items,
            icons,
            icon_camera,
            icon_camera_bind_group,
            precipitation,
            particles,
            sky,
            ui,
            text,
            started: std::time::Instant::now(),
        })
    }

    /// Copies one mesh's vertices to the GPU, first growing the shared index buffer if
    /// this mesh has more quads than it covers.
    ///
    /// * `mesh`: The geometry. Must not be empty: the game sends `None` instead.
    fn upload_buffers(&mut self, mesh: &MeshData) -> GpuBuffers {
        let quad_count = mesh.quad_count();
        if quad_count > self.quad_indices.capacity {
            let capacity = quad_count.next_power_of_two();
            self.quad_indices = QuadIndices::new(&self.device, capacity);
        }
        let vertex_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Chunk Vertex Buffer"),
                contents: bytemuck::cast_slice(&mesh.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        GpuBuffers {
            vertex_buffer,
            quad_count,
        }
    }

    /// Makes the small uniform holding where a chunk sits in the world, and its bind
    /// group.
    ///
    /// * `pos`: The chunk.
    fn origin_bind_group(&self, pos: ChunkPos) -> wgpu::BindGroup {
        let origin = ChunkUniform {
            origin: [
                (pos[0] * CHUNK_X as i32) as f32,
                (pos[1] * CHUNK_Y as i32) as f32,
                (pos[2] * CHUNK_Z as i32) as f32,
                0.0,
            ],
        };

        let origin_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Chunk Origin Buffer"),
                contents: bytemuck::bytes_of(&origin),
                usage: wgpu::BufferUsages::UNIFORM,
            });

        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Chunk Origin Bind Group"),
            layout: &self.chunk_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: origin_buffer.as_entire_binding(),
            }],
        })
    }

    /// Applies the game's mesh changes: uploads new section meshes, replacing any old
    /// ones for the same section, and drops the meshes of sections that no longer have
    /// any. A chunk's origin is made with its first section and dropped with its last.
    ///
    /// * `updates`: The changes, as produced by the game each frame. An update with
    ///   neither part removes the section.
    pub fn apply_mesh_update(&mut self, updates: Vec<MeshUpdate>) {
        for update in updates {
            let chunk = chunk_of(update.pos);
            let section = update.pos[1] as usize;
            if update.is_removal() {
                if let Some(gpu) = self.meshes.get_mut(&chunk) {
                    if let Some(old) = gpu.sections[section].take() {
                        self.mesh_bytes -= old.bytes();
                    }
                    if gpu.sections.iter().all(Option::is_none) {
                        self.meshes.remove(&chunk);
                    }
                }
                continue;
            }
            let uploaded = GpuSection {
                opaque: update.opaque.as_ref().map(|m| self.upload_buffers(m)),
                translucent: update.translucent.as_ref().map(|m| self.upload_buffers(m)),
            };
            if !self.meshes.contains_key(&chunk) {
                let origin_bind_group = self.origin_bind_group(chunk);
                self.meshes.insert(
                    chunk,
                    GpuChunk {
                        origin_bind_group,
                        sections: Default::default(),
                    },
                );
            }
            self.mesh_bytes += uploaded.bytes();
            let slot = &mut self.meshes.get_mut(&chunk).unwrap().sections[section];
            if let Some(old) = slot.replace(uploaded) {
                self.mesh_bytes -= old.bytes();
            }
        }
    }

    /// Switches between waiting for the screen before showing each frame (vsync) and
    /// drawing as fast as the machine can.
    pub fn toggle_frame_cap(&mut self) {
        // `AutoNoVsync` is wgpu's pick of whichever unlocked mode there is (Immediate, else
        // Mailbox), falling back to vsync where there's neither.
        self.config.present_mode = if self.config.present_mode == wgpu::PresentMode::Fifo {
            wgpu::PresentMode::AutoNoVsync
        } else {
            wgpu::PresentMode::Fifo
        };
        self.surface.configure(&self.device, &self.config);
    }

    /// What the renderer holds, for the debug screen.
    pub fn stats(&self) -> GpuStats {
        GpuStats {
            mesh_bytes: self.mesh_bytes,
            unlocked: self.config.present_mode != wgpu::PresentMode::Fifo,
        }
    }

    /// A section's meshes and its chunk's origin, if it has any on the GPU.
    ///
    /// * `pos`: The section.
    fn section(&self, pos: SectionPos) -> Option<(&GpuSection, &wgpu::BindGroup)> {
        let chunk = self.meshes.get(&chunk_of(pos))?;
        let section = chunk
            .sections
            .get(usize::try_from(pos[1]).ok()?)?
            .as_ref()?;
        Some((section, &chunk.origin_bind_group))
    }

    /// Resizes the surface and the depth buffer to match the window.
    ///
    /// Ignored if either dimension is zero, which can't be configured (a minimised
    /// window); the next real resize sets it up again.
    ///
    /// * `width`: The new width in pixels.
    /// * `height`: The new height in pixels.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
            self.depth_texture = DepthTexture::new(&self.device, width, height);
        }
    }

    /// Draws one frame.
    ///
    /// Uploads the camera and outline target, clears the screen and the depth buffer,
    /// draws every visible chunk that has a mesh, then the outline, the HUD and the
    /// debug text on top, and presents.
    ///
    /// A frame that can't be drawn is skipped, not treated as a failure: the window
    /// timing out or being hidden, a validation error (logged), or an out-of-date
    /// surface (which is reconfigured for the next frame).
    ///
    /// * `snapshot`: What to draw: the camera, which chunks, the background colour
    ///   and the targeted block.
    ///
    /// Returns an error only if the surface was lost, which the caller can't recover
    /// from without recreating it.
    pub fn render(&mut self, snapshot: &FrameSnapshot) -> Result<(), RenderError> {
        let clock = self.started.elapsed().as_secs_f64();
        // Upload this frame's camera matrix.
        let uniform = CameraUniform::from_view_proj(
            snapshot.view_proj,
            snapshot.eye,
            snapshot.daylight,
            &snapshot.fog,
            snapshot.time_of_year,
            snapshot.warmth_of_year,
            clock,
        );
        self.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));
        self.sky.update(&self.queue, snapshot);
        self.precipitation
            .update(&self.queue, &snapshot.weather, snapshot.eye, clock);
        self.particles
            .update(&self.queue, &snapshot.particles, snapshot.eye);
        let items: Vec<ItemDraw> = snapshot.items.iter().map(ItemDraw::from).collect();
        self.items.update(&self.device, &items);
        self.outline
            .set_target(&self.device, &snapshot.target_shape);
        self.crack.set_crack(
            &self.device,
            snapshot
                .crack
                .map(|crack| (crack, &snapshot.crack_shape[..])),
        );

        let screen = (self.config.width, self.config.height);
        self.ui.update(
            &self.queue,
            screen,
            &hud_vertices(&snapshot.hud, screen),
            &count_vertices(&snapshot.hud, screen),
        );
        self.icons
            .update(&self.device, &hud_icons(&snapshot.hud, screen));
        let icon_camera =
            CameraUniform::for_icons(screen, snapshot.time_of_year, snapshot.warmth_of_year);
        self.queue
            .write_buffer(&self.icon_camera, 0, bytemuck::bytes_of(&icon_camera));
        self.text.prepare(
            &self.device,
            &self.queue,
            screen,
            snapshot.ui_scale,
            &snapshot.debug_lines,
            [
                snapshot.hud.tooltip.as_ref().map(|tip| {
                    let layout = tooltip::layout(screen, tip.name.len());
                    Label {
                        text: &tip.name,
                        at: layout.name,
                        size: layout.text_size,
                        opacity: 1.0,
                    }
                }),
                snapshot.hud.status.map(|message| {
                    let (at, size) = status::layout(screen, message.text.len());
                    Label {
                        text: message.text,
                        at,
                        size,
                        opacity: message.opacity,
                    }
                }),
            ],
        );

        let output = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(surface_texture) => surface_texture,
            wgpu::CurrentSurfaceTexture::Suboptimal(surface_texture) => surface_texture,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                eprintln!("surface texture validation error; skipping frame");
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            // TODO: check the docs for this variant. Proper recovery means
            // recreating the surface from the window.
            wgpu::CurrentSurfaceTexture::Lost => return Err(RenderError::SurfaceLost),
        };

        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Render Encoder"),
            });

        {
            // In water or lava there's no sky: what nothing covers is the fog.
            let [r, g, b] = if snapshot.fog.submerged {
                snapshot.fog.colour
            } else {
                snapshot.sky_colour
            };
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Render Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_texture.view,
                    depth_ops: Some(wgpu::Operations {
                        // Reverse-Z clears to the far plane (0.0).
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            if !snapshot.fog.submerged {
                self.sky.draw(&mut render_pass);
            }

            // Opaque geometry first, in any order: the depth buffer sorts it out.
            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
            render_pass.set_bind_group(2, &self.texture_bind_group, &[]);
            // One index buffer for every chunk.
            render_pass.set_index_buffer(
                self.quad_indices.buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            for &pos in &snapshot.visible_sections {
                if let Some((section, origin)) = self.section(pos)
                    && let Some(buffers) = &section.opaque
                {
                    render_pass.set_bind_group(1, origin, &[]);
                    draw_buffers(&mut render_pass, buffers);
                }
            }

            self.items.draw(
                &mut render_pass,
                &self.camera_bind_group,
                &self.texture_bind_group,
            );

            // Then translucent geometry, blended over it, farthest sections first.
            let with_water: Vec<SectionPos> = snapshot
                .visible_sections
                .iter()
                .copied()
                .filter(|&pos| {
                    self.section(pos)
                        .is_some_and(|(s, _)| s.translucent.is_some())
                })
                .collect();
            render_pass.set_pipeline(&self.translucent_pipeline);
            render_pass.set_index_buffer(
                self.quad_indices.buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            for pos in back_to_front(with_water, snapshot.eye) {
                if let Some((section, origin)) = self.section(pos)
                    && let Some(buffers) = &section.translucent
                {
                    render_pass.set_bind_group(1, origin, &[]);
                    draw_buffers(&mut render_pass, buffers);
                }
            }
            self.particles.draw(
                &mut render_pass,
                &self.camera_bind_group,
                &self.texture_bind_group,
            );
            self.precipitation
                .draw(&mut render_pass, &self.camera_bind_group);
            self.crack.draw(&mut render_pass, &self.camera_bind_group);
            self.outline.draw(&mut render_pass, &self.camera_bind_group);
            self.ui
                .draw_under(&mut render_pass, &self.texture_bind_group);
            self.text.draw(&mut render_pass);
        }
        {
            // The icons get a depth buffer of their own, so the world can't hide them,
            // and the stack numbers go over them.
            let mut icon_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Icon Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_texture.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            self.icons.draw(
                &mut icon_pass,
                &self.icon_camera_bind_group,
                &self.texture_bind_group,
            );
            self.ui.draw_over(&mut icon_pass, &self.texture_bind_group);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(output);
        self.text.end_frame();

        Ok(())
    }
}

/// Draws one mesh's buffer. The pipeline, bind groups and shared quad index buffer must
/// already be set.
fn draw_buffers(render_pass: &mut wgpu::RenderPass<'_>, buffers: &GpuBuffers) {
    render_pass.set_vertex_buffer(0, buffers.vertex_buffer.slice(..));
    render_pass.draw_indexed(0..buffers.quad_count * 6, 0, 0..1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shader_is_valid() {
        // Naga is the compiler wgpu runs these through when the game starts; here a
        // mistake in one fails a test instead.
        use wgpu::naga::{front::wgsl, valid};
        for (name, source) in [
            ("block", include_str!("shaders/block.wgsl")),
            ("crack", include_str!("shaders/crack.wgsl")),
            ("outline", include_str!("shaders/outline.wgsl")),
            ("items", items::SHADER),
            ("particles", particles::SHADER),
            ("precipitation", include_str!("shaders/precipitation.wgsl")),
            ("sky", include_str!("shaders/sky.wgsl")),
            ("ui", include_str!("shaders/ui.wgsl")),
        ] {
            let module = wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{name}.wgsl: {}", e.emit_to_string(source)));
            let flags = valid::ValidationFlags::all();
            valid::Validator::new(flags, valid::Capabilities::default())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}.wgsl: {}", e.emit_to_string(source)));
        }
    }

    #[test]
    fn translucent_sections_are_drawn_farthest_first() {
        let eye = [8.0, 100.0, 8.0]; // inside section [0, 6, 0]
        let order = back_to_front(
            vec![[0, 6, 0], [3, 6, 0], [-1, 6, 0], [0, 6, 2], [0, 0, 0]],
            eye,
        );
        assert_eq!(
            order,
            vec![[0, 0, 0], [3, 6, 0], [0, 6, 2], [-1, 6, 0], [0, 6, 0]]
        );
    }
}
