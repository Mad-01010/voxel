//! Draws the cracks over the block being broken: its faces again, with one of ten crack
//! pictures on them, blended over the scene. Owns its pipeline, its textures and its vertex
//! buffer; knows nothing about the world, only a block's faces and a stage.

use wgpu::util::DeviceExt;

use crate::{
    render::depth::DEPTH_FORMAT,
    ui::crack::{CrackVertex, crack_vertices},
    world::snapshot::{CRACK_STAGES, Crack, ShapeQuad},
};

/// The crack pictures, one above the next (`engine/gen/destroy_gen.py`).
const STRIP: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/textures/destroy.png"
));
/// One picture's size, in pixels.
const SIZE: u32 = 16;
/// The strip's pixels: every picture's rows, one after another, which is also the order the
/// GPU wants its layers in.
///
/// # Panics
/// If the strip can't be decoded or isn't [`CRACK_STAGES`] pictures of [`SIZE`] pixels.
fn decode_strip() -> Vec<u8> {
    let image = image::load_from_memory(STRIP)
        .expect("the crack textures are a valid image")
        .to_rgba8();
    assert_eq!(image.dimensions(), (SIZE, SIZE * CRACK_STAGES as u32));
    image.into_raw()
}

/// The crack pass.
pub struct CrackRenderer {
    pipeline: wgpu::RenderPipeline,
    /// The pictures and their sampler (group 1).
    textures: wgpu::BindGroup,
    /// The faces and how many vertices they are, or `None` when nothing's cracked. Made
    /// again only when the crack or the shape changes.
    faces: Option<(wgpu::Buffer, u32)>,
    /// What the faces were made from.
    shown: Option<(Crack, Vec<ShapeQuad>)>,
}

impl CrackRenderer {
    /// Builds the pipeline and uploads the pictures.
    ///
    /// * `device`, `queue`: The GPU.
    /// * `camera_layout`: The layout of the camera's bind group (group 0).
    /// * `colour_format`: The format of what's drawn onto.
    /// * `block_textures`: The blocks' texture array.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera_layout: &wgpu::BindGroupLayout,
        colour_format: wgpu::TextureFormat,
        block_textures: &wgpu::TextureView,
    ) -> Self {
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Crack Textures"),
                size: wgpu::Extent3d {
                    width: SIZE,
                    height: SIZE,
                    depth_or_array_layers: CRACK_STAGES as u32,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &decode_strip(),
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // Nearest, so the pixels stay square; repeating, as a face that reaches out of its
        // cell (a nudged plant) has coordinates past 1.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Crack Sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Crack Bind Group Layout"),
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
        let textures = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Crack Bind Group"),
            layout: &texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(block_textures),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Crack Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/crack.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Crack Pipeline Layout"),
            bind_group_layouts: &[Some(camera_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        // The same order as the fields of `CrackVertex`, and the shader's @location numbers.
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Uint32, 3 => Float32x2, 4 => Uint32, 5 => Uint32
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Crack Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<CrackVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: colour_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            // Back faces are dropped, as the blocks' are: a plant has both sides as faces of
            // their own, and would be cracked twice over.
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            // Hidden behind nearer blocks, but never hiding anything: it's see-through.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                // Reverse-Z: nearer geometry has a larger depth value.
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Self {
            pipeline,
            textures,
            faces: None,
            shown: None,
        }
    }

    /// Call once a frame, before drawing: what's cracked and the faces it has, or `None`
    /// for no cracks.
    ///
    /// * `device`: The GPU.
    /// * `crack`: The block and how cracked it is, with its shape.
    pub fn set_crack(&mut self, device: &wgpu::Device, crack: Option<(Crack, &[ShapeQuad])>) {
        let same = match (&self.shown, crack) {
            (Some((was, shape)), Some((now, new_shape))) => *was == now && shape == new_shape,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.shown = crack.map(|(crack, shape)| (crack, shape.to_vec()));
        self.faces = crack.and_then(|(crack, shape)| {
            let vertices = crack_vertices(shape, crack.cell, crack.stage);
            // A buffer can't be empty.
            (!vertices.is_empty()).then(|| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Crack Vertex Buffer"),
                    contents: bytemuck::cast_slice(&vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                (buffer, vertices.len() as u32)
            })
        });
    }

    /// Draws inside the main render pass, after the chunks.
    ///
    /// * `pass`: The render pass.
    /// * `camera`: The camera's bind group.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, camera: &wgpu::BindGroup) {
        let Some((buffer, count)) = &self.faces else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.textures, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..*count, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_holds_every_stage() {
        assert_eq!(
            decode_strip().len() as u32,
            SIZE * SIZE * 4 * CRACK_STAGES as u32
        );
    }

    #[test]
    fn each_stage_has_more_cracks_than_the_one_before() {
        let pixels = decode_strip();
        let frame = (SIZE * SIZE * 4) as usize;
        let cracked: Vec<usize> = pixels
            .chunks(frame)
            .map(|stage| stage.chunks(4).filter(|p| p[3] > 0).count())
            .collect();
        assert!(cracked[0] > 0, "stage 0 is bare");
        assert!(cracked.windows(2).all(|w| w[0] < w[1]), "{cracked:?}");
    }
}
