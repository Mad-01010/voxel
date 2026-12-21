//! Draws falling rain and snow: a sheet of streaks or flakes in each column of blocks near the
//! camera (the drawing half of TFC's `LevelRendererExtension.renderSnowAndRain`, itself
//! Minecraft's). Owns its pipeline, its textures and one small buffer.
//!
//! **Instancing.** The buffer holds one [`Sheet`] per column, not its corners: the GPU runs the
//! vertex shader six times for each, and the shader works out the corners from the sheet. So a
//! downpour is under 35 KB a frame.
//!
//! Knows nothing about the world, only a [`WeatherSnapshot`]. Departures: no wind, so it falls
//! straight down; the random numbers are ours.

use wgpu::util::DeviceExt;

use crate::{
    render::depth::DEPTH_FORMAT,
    world::snapshot::{FallingColumn, WeatherSnapshot},
};

/// A weather texture, compiled into the binary.
macro_rules! texture {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/textures/weather/",
            $name,
            ".png"
        ))
    };
}

/// The textures: rain from light to heavy, then snow. Also the layers of the texture array.
const TEXTURES: [&[u8]; 8] = [
    texture!("rain_0"),
    texture!("rain_1"),
    texture!("rain_2"),
    texture!("rain_3"),
    texture!("snow_0"),
    texture!("snow_1"),
    texture!("snow_2"),
    texture!("snow_3"),
];
/// The layer snow starts at.
const SNOW: u32 = 4;
/// The textures' size, in pixels: four blocks tall.
const SIZE: (u32, u32) = (64, 256);
/// The most sheets: 15 blocks every way.
const MAX_SHEETS: usize = 31 * 31;
/// Game ticks a second: what the speeds below go by.
const TICKS_PER_SECOND: f64 = 20.0;

/// One column of falling rain or snow, as the shader reads it. Must match `Sheet` in
/// `precipitation.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct Sheet {
    /// The middle of its column (x, z in the first and third), its bottom (second) and top
    /// (fourth).
    place: [f32; 4],
    /// How far its texture has slid, across and down.
    slide: [f32; 2],
    /// How solid it is, and the block light on it, each 0 to 1.
    look: [f32; 2],
    /// Its texture's layer.
    layer: u32,
}

/// Three random numbers from 0 to 1 for a column, always the same ones.
///
/// * `x`, `z`: The column.
fn column_random(x: i32, z: i32) -> [f64; 3] {
    let mut h = (x as u32).wrapping_mul(73_856_093) ^ (z as u32).wrapping_mul(83_492_791);
    std::array::from_fn(|_| {
        h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
        h ^= h >> 15;
        f64::from(h) / f64::from(u32::MAX)
    })
}

/// How one column looks at a moment.
///
/// * `column`: The column.
/// * `weather`: The weather it's part of.
/// * `eye`: The camera's position.
/// * `radius`: How far off the farthest column is, in blocks.
/// * `clock`: Seconds since the renderer started.
///
/// Returns `None` for the one the camera's in: there's no telling which way to turn it.
fn sheet(
    column: &FallingColumn,
    weather: &WeatherSnapshot,
    eye: [f32; 3],
    radius: f32,
    clock: f64,
) -> Option<Sheet> {
    let (x, z) = (column.x as f32 + 0.5, column.z as f32 + 0.5);
    let (dx, dz) = (x - eye[0], z - eye[2]);
    if eye[0].floor() as i32 == column.x && eye[2].floor() as i32 == column.z {
        return None;
    }
    let ticks = clock * TICKS_PER_SECOND;
    let [a, b, c] = column_random(column.x, column.z);
    // Thinner farther off.
    let far = ((dx * dx + dz * dz).sqrt() / radius).min(1.0);
    let near = 1.0 - far * far;
    let block_light = f32::from(column.block_light);
    let heaviness = ((weather.intensity * 4.0) as u32).min(3);
    let (slide, solid, block_light, layer) = if column.snow {
        // Down a texture in 512 ticks, wandering a little each its own way.
        let across = b + ticks * 0.01 * (2.0 * a - 1.0);
        let down = c - ticks / 512.0 + ticks * 0.001 * (2.0 * b - 1.0);
        // Minecraft keeps snow from going dark.
        let light = (block_light * 3.0 + 15.0) / 4.0;
        ([across, down], near * 0.3 + 0.5, light, SNOW + heaviness)
    } else {
        // Three to four textures in 32 ticks, each column starting somewhere else.
        let down = -(ticks + a * 256.0) / 32.0 * (3.0 + b);
        ([0.0, down], near * 0.5 + 0.5, block_light, heaviness)
    };
    Some(Sheet {
        place: [x, column.bottom as f32, z, column.top as f32],
        // Only the fraction matters, and a float keeps it better by itself.
        slide: slide.map(|s| s.rem_euclid(1.0) as f32),
        look: [solid * weather.level, block_light / 15.0],
        layer,
    })
}

/// The pipeline and GPU resources for rain and snow.
pub struct PrecipitationRenderer {
    pipeline: wgpu::RenderPipeline,
    /// Binds the textures and their sampler (group 1).
    textures: wgpu::BindGroup,
    /// This frame's [`Sheet`]s.
    sheets: wgpu::Buffer,
    /// How many there are.
    count: u32,
}

impl PrecipitationRenderer {
    /// Builds the pipeline and uploads the textures.
    ///
    /// * `device`, `queue`: The GPU.
    /// * `camera_layout`: The layout of the camera's bind group (group 0).
    /// * `colour_format`: The format of what's drawn onto.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera_layout: &wgpu::BindGroupLayout,
        colour_format: wgpu::TextureFormat,
    ) -> Self {
        let pixels: Vec<u8> = TEXTURES.iter().flat_map(|png| decode(png)).collect();
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Precipitation Textures"),
                size: wgpu::Extent3d {
                    width: SIZE.0,
                    height: SIZE.1,
                    depth_or_array_layers: TEXTURES.len() as u32,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &pixels,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Precipitation Sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Precipitation Bind Group Layout"),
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
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let textures = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Precipitation Bind Group"),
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
            ],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Precipitation Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/precipitation.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Precipitation Pipeline Layout"),
            bind_group_layouts: &[Some(camera_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        // The same order as the fields of `Sheet`, and the shader's @location numbers.
        let attributes =
            wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2, 2 => Float32x2, 3 => Uint32];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Precipitation Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Sheet>() as u64,
                    // The next sheet for each instance, not for each vertex.
                    step_mode: wgpu::VertexStepMode::Instance,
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
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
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
            sheets: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Precipitation Sheets"),
                size: (MAX_SHEETS * std::mem::size_of::<Sheet>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
        }
    }

    /// Call once a frame, before drawing: uploads what's falling.
    ///
    /// * `queue`: The GPU queue.
    /// * `weather`: The weather.
    /// * `eye`: The camera's position, in blocks.
    /// * `clock`: Seconds since the renderer started.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        weather: &WeatherSnapshot,
        eye: [f32; 3],
        clock: f64,
    ) {
        let sheets = sheets(weather, eye, clock);
        self.count = sheets.len() as u32;
        if !sheets.is_empty() {
            queue.write_buffer(&self.sheets, 0, bytemuck::cast_slice(&sheets));
        }
    }

    /// Draws inside the main render pass, after the chunks.
    ///
    /// * `pass`: The render pass.
    /// * `camera`: The camera's bind group.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, camera: &wgpu::BindGroup) {
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.textures, &[]);
        pass.set_vertex_buffer(0, self.sheets.slice(..));
        pass.draw(0..6, 0..self.count);
    }
}

/// Every sheet of a frame, farthest first, so that each blends over what's behind it.
///
/// * `weather`, `eye`, `clock`: As [`PrecipitationRenderer::update`]'s.
fn sheets(weather: &WeatherSnapshot, eye: [f32; 3], clock: f64) -> Vec<Sheet> {
    let distance = |x: f32, z: f32| (x - eye[0]).hypot(z - eye[2]);
    let radius = weather
        .columns
        .iter()
        .map(|c| (c.x as f32 + 0.5 - eye[0]).abs())
        .fold(1.0, f32::max);
    let mut sheets: Vec<Sheet> = weather
        .columns
        .iter()
        .filter_map(|column| sheet(column, weather, eye, radius, clock))
        .take(MAX_SHEETS)
        .collect();
    sheets.sort_by(|a, b| {
        let far = |sheet: &Sheet| distance(sheet.place[0], sheet.place[2]);
        far(b).total_cmp(&far(a))
    });
    sheets
}

/// A texture's pixels.
///
/// * `png`: The file.
///
/// # Panics
/// If it can't be decoded, or isn't [`SIZE`].
fn decode(png: &[u8]) -> Vec<u8> {
    let image = image::load_from_memory(png)
        .expect("the weather textures are valid images")
        .to_rgba8();
    assert_eq!(image.dimensions(), SIZE);
    image.into_raw()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weather(snow: bool) -> WeatherSnapshot {
        let columns = (0..31 * 31).map(|i| FallingColumn {
            x: i % 31 - 15,
            z: i / 31 - 15,
            bottom: 100,
            top: 130,
            snow,
            block_light: 5,
        });
        WeatherSnapshot {
            level: 0.5,
            intensity: 0.6,
            columns: columns.collect(),
        }
    }

    #[test]
    fn every_texture_is_the_same_size() {
        for png in TEXTURES {
            assert_eq!(decode(png).len() as u32, SIZE.0 * SIZE.1 * 4);
        }
    }

    #[test]
    fn every_column_but_the_cameras_has_a_sheet_farthest_first() {
        let eye = [0.3, 110.0, 0.7];
        let sheets = sheets(&weather(false), eye, 12.5);
        assert_eq!(sheets.len(), MAX_SHEETS - 1);
        let far = |s: &Sheet| (s.place[0] - eye[0]).hypot(s.place[2] - eye[2]);
        assert!(sheets.is_sorted_by(|a, b| far(a) >= far(b)));
        for sheet in &sheets {
            assert!((0.0..=0.5).contains(&sheet.look[0]), "{sheet:?}");
            assert_eq!(sheet.layer, 2, "fairly heavy rain");
        }
        // Nearer is more solid.
        assert!(sheets[0].look[0] < sheets[959].look[0]);
    }

    #[test]
    fn rain_falls_much_faster_than_snow_and_both_fall_down() {
        // The texture slides towards -v, which is up it: so what's on it moves down.
        let fallen = |snow: bool| {
            let at = |clock| {
                sheet(
                    &weather(snow).columns[0],
                    &weather(snow),
                    [0.0; 3],
                    15.0,
                    clock,
                )
                .unwrap()
            };
            let (before, after) = (at(100.0), at(100.01));
            (before.slide[1] - after.slide[1]).rem_euclid(1.0) * 4.0 / 0.01
        };
        let (rain, snow) = (fallen(false), fallen(true));
        assert!((7.0..10.1).contains(&rain), "{rain} blocks a second");
        assert!((0.05..0.3).contains(&snow), "{snow} blocks a second");
        assert_eq!(sheets(&weather(true), [0.0; 3], 0.0)[0].layer, SNOW + 2);
    }
}
