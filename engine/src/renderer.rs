use std::{collections::HashMap, sync::Arc};

use cgmath::SquareMatrix;
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::{
    chunk::{CHUNK_X, CHUNK_Y, CHUNK_Z, ChunkPos},
    depth::{DEPTH_FORMAT, DepthTexture},
    icons,
    mesh::MeshData,
    outline_renderer::OutlineRenderer,
    sky_renderer::SkyRenderer,
    snapshot::{FogSnapshot, FrameSnapshot, MeshUpdate},
    texture_assets,
    ui::hud_vertices,
    ui_renderer::UiRenderer,
    vertex::Vertex,
};

/// Converts a projection matrix from OpenGL's depth range to wgpu's.
///
/// `cgmath` builds projections for OpenGL, where clip-space depth runs from -1 to 1.
/// wgpu expects 0 to 1, so this squashes and shifts z (`z * 0.5 + w * 0.5`) and
/// leaves x and y alone.
#[rustfmt::skip]
const OPENGL_TO_WGPU: cgmath::Matrix4<f32> = cgmath::Matrix4::new(
    1.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 0.5, 0.0,
    0.0, 0.0, 0.5, 1.0,
);

/// The camera data as the shader reads it: one matrix, laid out for the GPU.
#[repr(C)]
#[derive(Debug, Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct CameraUniform {
    /// World space to clip space, in wgpu's depth range.
    view_proj: [[f32; 4]; 4],
    /// x = daylight (0 = night, 1 = noon). The rest is padding to keep 16-byte alignment.
    sky: [f32; 4],
    /// xyz: the camera's position in the world. w: unused.
    eye: [f32; 4],
    /// rgb: the colour distant terrain fades to. w: unused.
    fog_colour: [f32; 4],
}

impl CameraUniform {
    /// Builds the uniform from the game's matrix, applying [`OPENGL_TO_WGPU`].
    ///
    /// * `view_proj`: The camera's view-projection matrix, in OpenGL conventions.
    ///  * `daylight`: How much sky light reaches the ground, 0.0 to 1.0.
    fn from_view_proj(
        view_proj: cgmath::Matrix4<f32>,
        eye: [f32; 3],
        daylight: f32,
        fog: &FogSnapshot,
    ) -> Self {
        Self {
            view_proj: (OPENGL_TO_WGPU * view_proj).into(),
            sky: [daylight, fog.start, fog.end, 0.0],
            eye: [eye[0], eye[1], eye[2], 0.0],
            fog_colour: [fog.colour[0], fog.colour[1], fog.colour[2], 0.0],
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

/// One chunk's mesh, uploaded to the GPU.
struct GpuMesh {
    /// The mesh's vertices.
    vertex_buffer: wgpu::Buffer,
    /// The triangles, as positions in the vertex buffer.
    index_buffer: wgpu::Buffer,
    /// How many indices to draw.
    index_count: u32,
    /// Binds this chunk's [`ChunkUniform`], so it's drawn in the right place.
    origin_bind_group: wgpu::BindGroup,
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
    /// The pipeline that draws chunk meshes.
    pipeline: wgpu::RenderPipeline,
    /// The uploaded mesh of every chunk that has one.
    meshes: HashMap<ChunkPos, GpuMesh>,
    /// The camera uniform, rewritten every frame.
    camera_buffer: wgpu::Buffer,
    /// Binds the camera uniform (group 0).
    camera_bind_group: wgpu::BindGroup,
    /// Binds the block texture array and its sampler (group 2).
    texture_bind_group: wgpu::BindGroup,
    /// The depth buffer, the same size as the surface.
    depth_texture: DepthTexture,
    /// The layout of the per-chunk origin bind group (group 1), needed whenever a
    /// mesh is uploaded.
    chunk_bind_group_layout: wgpu::BindGroupLayout,
    /// Draws the wireframe around the targeted block.
    outline: OutlineRenderer,
    /// Draw the sky.
    sky: SkyRenderer,
    /// Draw the UI.
    ui: UiRenderer,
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
                required_limits: wgpu::Limits::default(),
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
                colour: [0.0; 3],
                start: 0.0,
                end: 1.0,
            },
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
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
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

        let render_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Render Pipeline"),
            layout: Some(&render_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(Vertex::layout())],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent::REPLACE,
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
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

        let outline = OutlineRenderer::new(&device, &camera_bind_group_layout, config.format);
        let sky = SkyRenderer::new(&device, &queue, config.format);
        let ui = UiRenderer::new(&device, &texture_bind_group_layout, config.format);

        surface.configure(&device, &config);
        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline: render_pipeline,
            meshes: HashMap::new(),
            camera_buffer,
            camera_bind_group,
            texture_bind_group,
            depth_texture,
            chunk_bind_group_layout,
            outline,
            sky,
            ui,
        })
    }

    /// Copies a chunk's mesh to the GPU: vertex and index buffers, and a small
    /// uniform holding where the chunk sits in the world.
    ///
    /// * `pos`: The chunk the mesh belongs to.
    /// * `mesh`: The geometry to upload. Must not be empty: the game sends `None`
    ///   instead of an empty mesh.
    ///
    /// Returns the uploaded mesh. It isn't stored here: see
    /// [`Renderer::apply_mesh_update`].
    fn upload_mesh(&self, pos: ChunkPos, mesh: &MeshData) -> GpuMesh {
        let vertex_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Chunk Vertex Buffer"),
                contents: bytemuck::cast_slice(&mesh.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let index_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Index Buffer"),
                contents: bytemuck::cast_slice(&mesh.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        let index_count = mesh.indices.len() as u32;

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

        let origin_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Chunk Origin Bind Group"),
            layout: &self.chunk_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: origin_buffer.as_entire_binding(),
            }],
        });

        GpuMesh {
            vertex_buffer,
            index_buffer,
            index_count,
            origin_bind_group,
        }
    }

    /// Applies the game's mesh changes: uploads new meshes, replacing any old one for
    /// the same chunk, and drops the meshes of chunks that no longer have any.
    ///
    /// * `updates`: The changes, as produced by the game each frame. A mesh of
    ///   `None` removes the chunk's mesh.
    pub fn apply_mesh_update(&mut self, updates: Vec<MeshUpdate>) {
        for update in updates {
            match update.mesh {
                Some(mesh) => {
                    let gpu_mesh = self.upload_mesh(update.pos, &mesh);
                    self.meshes.insert(update.pos, gpu_mesh);
                }
                None => {
                    self.meshes.remove(&update.pos);
                }
            }
        }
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
    /// draws every visible chunk that has a mesh, then the outline on top, and
    /// presents.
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
        // Upload this frame's camera matrix.
        let uniform = CameraUniform::from_view_proj(
            snapshot.view_proj,
            snapshot.eye,
            snapshot.daylight,
            &snapshot.fog,
        );
        self.queue
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&uniform));
        self.sky.update(
            &self.queue,
            snapshot.view_proj, // see the note below about the depth-range correction
            snapshot.sun_direction,
            snapshot.daylight,
            snapshot.sky_colour,
            snapshot.fog.colour,
        );
        self.outline.set_target(&self.queue, snapshot.target_block);

        let screen = (self.config.width, self.config.height);
        let hud_vertices = hud_vertices(&snapshot.hud, screen, icons::block_icon);
        self.ui.update(&self.queue, screen, &hud_vertices);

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
            let [r, g, b] = snapshot.sky_colour;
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
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            self.sky.draw(&mut render_pass);

            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
            render_pass.set_bind_group(2, &self.texture_bind_group, &[]);
            for pos in &snapshot.visible_chunks {
                let Some(mesh) = self.meshes.get(pos) else {
                    continue;
                };
                render_pass.set_bind_group(1, &mesh.origin_bind_group, &[]);

                render_pass.set_vertex_buffer(0, mesh.vertex_buffer.slice(..));
                render_pass
                    .set_index_buffer(mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                render_pass.draw_indexed(0..mesh.index_count, 0, 0..1);
            }
            self.outline.draw(&mut render_pass, &self.camera_bind_group);
            self.ui.draw(&mut render_pass, &self.texture_bind_group);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(output);

        Ok(())
    }
}
