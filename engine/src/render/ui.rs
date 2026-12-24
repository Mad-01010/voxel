//! Draws the HUD quads from [`crate::ui`]. Owns one pipeline and one vertex buffer,
//! and knows nothing about what the quads mean.

use crate::{render::depth::DEPTH_FORMAT, ui::UiVertex};

/// The most vertices one frame's HUD may have. Stack numbers make nine slots a few hundred
/// quads, so this is generous. Extra vertices are dropped, a whole quad at a time.
const MAX_VERTICES: usize = 6 * 1024;

/// How a [`UiVertex`] maps onto the shader's inputs. Offsets are worked out from the
/// order and sizes, so this has to follow the field order of `UiVertex`.
const ATTRIBS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x2, // position
    1 => Float32x2, // uv
    2 => Float32x4, // colour
    3 => Uint32,    // layer
];

/// The window size as the shader reads it. Must match `Screen` in `ui.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ScreenUniform {
    /// Window size in pixels.
    size: [f32; 2],
    /// Pads the struct to 16 bytes, as uniform buffers require.
    _pad: [f32; 2],
}

/// The pipeline and GPU resources for drawing the HUD.
pub struct UiRenderer {
    /// Draws triangles with alpha blending and no depth write.
    pipeline: wgpu::RenderPipeline,
    /// Holds the [`ScreenUniform`], rewritten every frame.
    screen_buffer: wgpu::Buffer,
    /// Binds `screen_buffer` to group 0.
    screen_bind_group: wgpu::BindGroup,
    /// This frame's vertices, rewritten every frame.
    vertex_buffer: wgpu::Buffer,
    /// How many vertices of `vertex_buffer` to draw this frame.
    vertex_count: u32,
    /// How many of them go under the icons.
    under_count: u32,
}

impl UiRenderer {
    /// Builds the pipeline and buffers.
    ///
    /// The pipeline's layout is two bind groups: the screen size (group 0, built here)
    /// and the block texture array (group 1, the one the terrain already uses). Blending
    /// is `ALPHA_BLENDING`. The pass has a depth attachment, so the pipeline must declare
    /// a depth state too (compare `Always`, no writes), or wgpu rejects it as incompatible.
    ///
    /// * `device`: The GPU device.
    /// * `texture_layout`: The layout of the block texture bind group.
    /// * `colour_format`: The format of the surface the HUD is drawn onto.
    pub fn new(
        device: &wgpu::Device,
        texture_layout: &wgpu::BindGroupLayout,
        colour_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("UI Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui.wgsl").into()),
        });

        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("UI Screen Buffer"),
            size: std::mem::size_of::<ScreenUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Only the vertex shader reads the screen size, to turn pixels into clip space.
        let screen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("UI Screen Bind Group Layout"),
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
        });

        let screen_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("UI Screen Bind Group"),
            layout: &screen_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen_buffer.as_entire_binding(),
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("UI Pipeline Layout"),
            bind_group_layouts: &[Some(&screen_layout), Some(texture_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("UI Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<UiVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRIBS,
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: colour_format,
                    // Colour is mixed with what's behind it by its alpha.
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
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
            // The HUD ignores the world's depth and never writes it: it's drawn last and
            // always on top. The state is only here because the pass has a depth attachment.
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

        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("UI Vertex Buffer"),
            size: (MAX_VERTICES * std::mem::size_of::<UiVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            screen_buffer,
            screen_bind_group,
            vertex_buffer,
            vertex_count: 0,
            under_count: 0,
        }
    }

    /// Call once a frame, before drawing: uploads the screen size and the vertices.
    ///
    /// * `queue`: The GPU queue.
    /// * `screen`: The window size in pixels, as (width, height).
    /// * `under`: The HUD's triangles that go under the icons.
    /// * `over`: The ones that go over them. Anything past `MAX_VERTICES` in all is
    ///   dropped, back to a whole quad so no half-drawn triangle is left over.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        screen: (u32, u32),
        under: &[UiVertex],
        over: &[UiVertex],
    ) {
        let screen_uniform = ScreenUniform {
            size: [screen.0 as f32, screen.1 as f32],
            _pad: [0.0; 2],
        };
        queue.write_buffer(&self.screen_buffer, 0, bytemuck::bytes_of(&screen_uniform));

        let vertices = [under, over].concat();
        self.under_count = under.len().min(MAX_VERTICES) as u32;
        let capped = vertices.len().min(MAX_VERTICES);
        let count = capped - capped % 6; // whole quads only
        self.vertex_count = count as u32;
        if count > 0 {
            queue.write_buffer(
                &self.vertex_buffer,
                0,
                bytemuck::cast_slice(&vertices[..count]),
            );
        }
    }

    /// Draws what goes under the icons, inside the main render pass, after everything else.
    ///
    /// * `pass`: The render pass to draw into.
    /// * `textures`: The block texture bind group, at group 1.
    pub fn draw_under(&self, pass: &mut wgpu::RenderPass<'_>, textures: &wgpu::BindGroup) {
        self.draw(pass, textures, 0..self.under_count);
    }

    /// Draws what goes over the icons, inside their pass, after them.
    ///
    /// * `pass`: The render pass to draw into.
    /// * `textures`: The block texture bind group, at group 1.
    pub fn draw_over(&self, pass: &mut wgpu::RenderPass<'_>, textures: &wgpu::BindGroup) {
        self.draw(pass, textures, self.under_count..self.vertex_count);
    }

    /// Draws some of the vertices.
    fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        textures: &wgpu::BindGroup,
        vertices: std::ops::Range<u32>,
    ) {
        if vertices.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.screen_bind_group, &[]);
        pass.set_bind_group(1, textures, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(vertices, 0..1);
    }
}
