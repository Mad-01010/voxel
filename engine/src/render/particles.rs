//! Draws the particles: a camera-facing square each, all in one draw call. Owns its pipeline,
//! its texture array and one buffer. The block textures and colour maps it also reads are the
//! chunk renderer's, borrowed by their bind group.
//!
//! Knows nothing about the world, only [`ParticleSprite`]s.

use wgpu::util::DeviceExt;

use crate::{
    render::{depth::DEPTH_FORMAT, particle_texture::LAYERS},
    world::snapshot::{ParticleSprite, SpriteImage},
};

/// The shader: the block shader (for its colours and light) with the particles' after it.
pub const SHADER: &str = concat!(
    include_str!("shaders/block.wgsl"),
    include_str!("shaders/particles.wgsl")
);

/// A particle texture, compiled into the binary.
macro_rules! texture {
    ($name:expr) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/particle/",
            $name,
            ".png"
        ))
        .as_slice()
    };
}

/// The four frames of a butterfly's or moth's wingbeat.
macro_rules! wings {
    ($name:literal) => {
        [
            texture!(concat!($name, "_1")),
            texture!(concat!($name, "_2")),
            texture!(concat!($name, "_3")),
            texture!(concat!($name, "_4")),
        ]
    };
}

/// Every texture but the insects', in the order of their layers.
const SINGLES: [&[u8]; 31] = [
    texture!("falling_leaf_0"),
    texture!("falling_leaf_1"),
    texture!("falling_leaf_2"),
    texture!("falling_leaf_3"),
    texture!("falling_leaf_4"),
    texture!("falling_leaf_5"),
    texture!("falling_leaf_6"),
    texture!("falling_leaf_7"),
    texture!("falling_leaf_8"),
    texture!("falling_leaf_9"),
    texture!("falling_leaf_10"),
    texture!("falling_leaf_11"),
    texture!("leaf1"),
    texture!("leaf2"),
    texture!("leaf3"),
    texture!("snowflake1"),
    texture!("snowflake2"),
    texture!("snowflake3"),
    texture!("snowflake4"),
    texture!("steam"),
    texture!("foam"),
    texture!("foam2"),
    texture!("foam_clear"),
    texture!("bubble"),
    texture!("spark"),
    texture!("wind"),
    texture!("drop"),
    texture!("smoke_0"),
    texture!("smoke_1"),
    texture!("smoke_2"),
    texture!("smoke_3"),
];

/// The butterflies, then the moths, in TFC's order.
const INSECTS: [[&[u8]; 4]; 14] = [
    wings!("golden_birdwing"),
    wings!("papilio_rumanzovia"),
    wings!("papilio_palinurus"),
    wings!("peacock"),
    wings!("sericinus"),
    wings!("papilio_blumei"),
    wings!("adonis_blue"),
    wings!("silverwashed_fritillary"),
    wings!("moth_saturnia"),
    wings!("moth_argema"),
    wings!("moth_attacus"),
    wings!("moth_luna"),
    wings!("moth_diaphora"),
    wings!("moth_trosia"),
];

/// A layer's width and height, in texels.
const SIZE: u32 = 16;
/// The most particles drawn.
const MAX_INSTANCES: usize = 4096;

/// One particle, as the shader reads it. Must match `Particle` in `particles.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    place: [f32; 4],
    picture: [f32; 4],
    colour: [f32; 4],
    climate: [u8; 4],
    layer: u32,
    tint: u32,
    light: [u8; 4],
    roll: f32,
    tint_at: [f32; 3],
}

/// A sprite as the shader wants it.
fn instance(sprite: &ParticleSprite) -> Instance {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (layer, picture, of_block) = match sprite.image {
        SpriteImage::Particle(texture) => {
            let across = texture.texels() as f32 / SIZE as f32;
            (texture.layer(), [0.0, 0.0, across, across], 0)
        }
        SpriteImage::Block { layer, corner } => (layer, [corner[0], corner[1], 0.25, 0.25], 255),
    };
    let [x, y, z] = sprite.position;
    Instance {
        place: [x, y, z, sprite.size],
        picture,
        colour: sprite.colour,
        climate: sprite.climate,
        layer,
        tint: sprite.tint,
        light: [byte(sprite.light[0]), byte(sprite.light[1]), of_block, 0],
        roll: sprite.roll,
        tint_at: sprite.tint_at,
    }
}

/// Every instance of a frame, farthest first, so each blends over what's behind it.
///
/// * `sprites`: The particles.
/// * `eye`: The camera's position.
fn instances(sprites: &[ParticleSprite], eye: [f32; 3]) -> Vec<Instance> {
    let far = |i: &Instance| (0..3).map(|a| (i.place[a] - eye[a]).powi(2)).sum::<f32>();
    let mut all: Vec<Instance> = sprites.iter().take(MAX_INSTANCES).map(instance).collect();
    all.sort_by(|a, b| far(b).total_cmp(&far(a)));
    all
}

/// Every texture's pixels, layer after layer, each in the top-left of its 16x16.
///
/// # Panics
/// If one can't be decoded, or is bigger than a layer.
fn pixels() -> Vec<u8> {
    let layer_bytes = (SIZE * SIZE * 4) as usize;
    let mut all = vec![0; layer_bytes * LAYERS as usize];
    let files = SINGLES.iter().chain(INSECTS.iter().flatten());
    for (layer, png) in all.chunks_exact_mut(layer_bytes).zip(files) {
        let image = image::load_from_memory(png)
            .expect("the particle textures are valid images")
            .to_rgba8();
        let (width, height) = image.dimensions();
        assert!(width <= SIZE && height <= SIZE);
        for (row, pixels) in image.chunks_exact(width as usize * 4).enumerate() {
            let start = row * SIZE as usize * 4;
            layer[start..start + pixels.len()].copy_from_slice(pixels);
        }
    }
    all
}

/// The pipeline and GPU resources for particles.
pub struct ParticleRenderer {
    pipeline: wgpu::RenderPipeline,
    /// Binds the particle textures (group 1).
    textures: wgpu::BindGroup,
    /// This frame's [`Instance`]s.
    instances: wgpu::Buffer,
    /// How many there are.
    count: u32,
}

impl ParticleRenderer {
    /// Builds the pipeline and uploads the textures.
    ///
    /// * `device`, `queue`: The GPU.
    /// * `camera_layout`: The layout of the camera's bind group (group 0).
    /// * `block_layout`: The layout of the block textures' bind group (group 2).
    /// * `colour_format`: The format of what's drawn onto.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera_layout: &wgpu::BindGroupLayout,
        block_layout: &wgpu::BindGroupLayout,
        colour_format: wgpu::TextureFormat,
    ) -> Self {
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Particle Textures"),
                size: wgpu::Extent3d {
                    width: SIZE,
                    height: SIZE,
                    depth_or_array_layers: LAYERS,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &pixels(),
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Particle Bind Group Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let textures = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Particle Bind Group"),
            layout: &texture_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Particle Shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Particle Pipeline Layout"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(&texture_layout),
                Some(block_layout),
            ],
            immediate_size: 0,
        });
        // The same order as the fields of `Instance`, and the shader's @location numbers.
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Unorm8x4,
            4 => Uint32, 5 => Uint32, 6 => Unorm8x4, 7 => Float32, 8 => Float32x3
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Particle Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_particle"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_particle"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: colour_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            // Hidden behind nearer blocks, but hiding nothing itself.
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
            instances: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Particle Instances"),
                size: (MAX_INSTANCES * std::mem::size_of::<Instance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
        }
    }

    /// Call once a frame, before drawing: uploads the particles.
    ///
    /// * `queue`: The GPU queue.
    /// * `sprites`: The particles.
    /// * `eye`: The camera's position, in blocks.
    pub fn update(&mut self, queue: &wgpu::Queue, sprites: &[ParticleSprite], eye: [f32; 3]) {
        let all = instances(sprites, eye);
        self.count = all.len() as u32;
        if !all.is_empty() {
            queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&all));
        }
    }

    /// Draws inside the main render pass, after the chunks.
    ///
    /// * `pass`: The render pass.
    /// * `camera`, `blocks`: The camera's and the block textures' bind groups.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        camera: &wgpu::BindGroup,
        blocks: &wgpu::BindGroup,
    ) {
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.textures, &[]);
        pass.set_bind_group(2, blocks, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..6, 0..self.count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::particle_texture::ParticleTexture;

    fn sprite(x: f32, image: SpriteImage) -> ParticleSprite {
        ParticleSprite {
            position: [x, 0.0, 0.0],
            size: 0.2,
            roll: 0.0,
            image,
            colour: [1.0; 4],
            tint: 0,
            climate: [0; 4],
            tint_at: [x, 0.0, 0.0],
            light: [1.0, 0.0],
        }
    }

    #[test]
    fn every_layer_has_its_texture() {
        assert_eq!(SINGLES.len() + INSECTS.len() * 4, LAYERS as usize);
        let all = pixels();
        let layers = all.as_chunks::<{ (SIZE * SIZE * 4) as usize }>().0;
        for (n, layer) in layers.iter().enumerate() {
            assert!(
                layer.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "layer {n} is empty"
            );
        }
        // The last of each sort of name is where its enum says.
        assert_eq!(ParticleTexture::Smoke(3).layer(), SINGLES.len() as u32 - 1);
        assert_eq!(ParticleTexture::Moth(5, 3).layer(), LAYERS - 1);
    }

    #[test]
    fn particles_are_drawn_farthest_first_with_their_part_of_the_picture() {
        let leaf = SpriteImage::Particle(ParticleTexture::FallingLeaf(0));
        let bit = SpriteImage::Block {
            layer: 7,
            corner: [0.5, 0.25],
        };
        let all = instances(&[sprite(1.0, leaf), sprite(5.0, bit)], [0.0; 3]);
        assert_eq!(all[0].place[0], 5.0);
        assert_eq!(all[0].picture, [0.5, 0.25, 0.25, 0.25]);
        assert_eq!((all[0].layer, all[0].light[2]), (7, 255));
        assert_eq!(all[1].picture, [0.0, 0.0, 3.0 / 16.0, 3.0 / 16.0]);
        assert_eq!(all[1].light[2], 0);
    }
}
