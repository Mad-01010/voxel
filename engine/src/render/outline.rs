//! Draws the wireframe around the targeted block. Owns its pipeline and one small
//! vertex buffer; knows nothing about the world, only the faces of a block.

use wgpu::util::DeviceExt;

use crate::{
    render::depth::DEPTH_FORMAT, ui::outline::outline_vertices, world::snapshot::ShapeQuad,
};

const ATTRIBS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];

pub struct OutlineRenderer {
    pipeline: wgpu::RenderPipeline,
    /// The lines and how many vertices they are, or `None` when there's no outline. Made
    /// again only when the shape changes, which is rarely.
    lines: Option<(wgpu::Buffer, u32)>,
    /// The shape the lines are round.
    shape: Vec<ShapeQuad>,
    /// Each texture layer's visible pixels (`TextureData::opaque_bounds`).
    bounds: Vec<[f32; 4]>,
}

impl OutlineRenderer {
    pub fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        colour_format: wgpu::TextureFormat,
        bounds: Vec<[f32; 4]>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Outline Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/outline.wgsl").into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Outline Pipeline Layout"),
            bind_group_layouts: &[Some(camera_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Outline Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 3]>() as u64,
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
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            // Hidden behind nearer blocks, but never writes depth: it only decorates.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                // Reverse-Z: nearer geometry has a larger depth value.
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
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
            lines: None,
            shape: Vec::new(),
            bounds,
        }
    }

    /// Call once a frame, before drawing: the faces of the block to outline, or none to
    /// hide it.
    pub fn set_target(&mut self, device: &wgpu::Device, shape: &[ShapeQuad]) {
        if self.shape == shape {
            return;
        }
        self.shape = shape.to_vec();
        let bounds = |layer: u32| self.bounds[layer as usize];
        let vertices = outline_vertices(shape, bounds);
        // A buffer can't be empty.
        self.lines = (!vertices.is_empty()).then(|| {
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Outline Vertex Buffer"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            (buffer, vertices.len() as u32)
        });
    }

    /// Draws inside the main render pass, after the chunks.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, camera: &wgpu::BindGroup) {
        let Some((buffer, count)) = &self.lines else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..*count, 0..1);
    }
}
