//! Draws items as small copies of their blocks: the ones lying in the world, turning, and
//! the icons in the hotbar, seen from a corner as Minecraft's are (a plant straight on). A
//! block's mesh is made the first time one is seen and kept; where each item is goes in an
//! instance buffer. Owns its pipeline and buffers; the textures and camera are lent.

use std::collections::HashMap;

use wgpu::util::DeviceExt;

use crate::{
    blocks::BlockId,
    meshing::mesher::{ITEM_SIZE, is_flat, item_extent, item_mesh},
    render::{depth::DEPTH_FORMAT, vertex::Vertex},
    ui::{Rect, slot_rects, tooltip, ui_scale},
    world::snapshot::{HudSnapshot, ItemSprite},
};

/// The shader: the block shader (for how blocks look) with the items' after it.
pub const SHADER: &str = concat!(
    include_str!("shaders/block.wgsl"),
    include_str!("shaders/items.wgsl")
);

/// An icon's corner-on view: turned an eighth round, then tipped forwards.
const ICON_TURN: f32 = std::f32::consts::FRAC_PI_4;
const ICON_TILT: f32 = std::f32::consts::FRAC_PI_6;
/// How tall a cube's icon is, in UI pixels.
const ICON_HEIGHT: f32 = 16.0;
/// How tall a cube is seen so, for each block of its side: cos 30 + root 2 sin 30.
const CUBE_HEIGHT: f32 = 1.573;
/// The most a small model's icon is blown up to fill its slot.
const MOST_BLOWN_UP: f32 = 2.0;
/// The climate icons are tinted for: a mild, green one.
const ICON_CLIMATE: [f32; 4] = [10.0, 250.0, 0.0, 0.0];

/// One item to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemDraw {
    /// What it is.
    pub item: BlockId,
    /// Where its middle goes, in the camera's space.
    pub position: [f32; 3],
    /// How far it's turned about the upright, in radians.
    pub angle: f32,
    /// The climate to tint it for.
    pub climate: [f32; 4],
    /// The sky and block light on it, 0 to 1.
    pub light: [f32; 2],
    /// How far its top is tipped towards +z, in radians.
    pub tilt: f32,
    /// How much it's scaled.
    pub scale: f32,
    /// How much of that scale its width gets.
    pub width: f32,
}

impl From<&ItemSprite> for ItemDraw {
    fn from(sprite: &ItemSprite) -> Self {
        Self {
            item: sprite.item,
            position: sprite.position,
            angle: sprite.angle,
            climate: sprite.climate,
            light: sprite.light,
            tilt: 0.0,
            scale: 1.0,
            width: 1.0,
        }
    }
}

/// The HUD's icons, for a camera that counts in screen pixels from the bottom left
/// corner: the hotbar's slots, and the tooltip's block and what's in hand.
///
/// * `hud`: What the HUD shows.
/// * `screen`: The window size in pixels, as (width, height).
pub fn hud_icons(hud: &HudSnapshot, screen: (u32, u32)) -> Vec<ItemDraw> {
    let scale = ui_scale(screen.1);
    let height = ICON_HEIGHT * scale as f32;
    let slots = slot_rects(screen, scale);
    let mut icons: Vec<ItemDraw> = slots
        .iter()
        .zip(hud.hotbar)
        .filter_map(|(slot, stack)| Some(icon(stack?.item, *slot, height, screen)))
        .collect();
    if let Some(tip) = &hud.tooltip {
        let layout = tooltip::layout(screen, tip.name.len());
        icons.push(icon(tip.item, layout.icon, layout.icon.h, screen));
        if let Some(tool) = tip.tool {
            icons.push(icon(tool, layout.tool, layout.tool.h, screen));
        }
    }
    icons
}

/// A block as an icon in the middle of a rectangle.
///
/// * `item`: The block.
/// * `at`: The rectangle, in screen pixels from the top left.
/// * `height`: How tall a cube is drawn, in screen pixels.
/// * `screen`: The window size in pixels, as (width, height).
fn icon(item: BlockId, at: Rect, height: f32, screen: (u32, u32)) -> ItemDraw {
    // A plant's plane runs corner to corner, so turned back it faces us, longer by
    // root 2 than it's tall: its width is drawn in to make it square again.
    let (angle, tilt, size, width) = if is_flat(item) {
        let width = std::f32::consts::FRAC_1_SQRT_2;
        (-ICON_TURN, 0.0, height / ITEM_SIZE, width)
    } else {
        // Something small (pebbles) is blown up to fill its space.
        let fill = (ITEM_SIZE / item_extent(item).max(0.01)).min(MOST_BLOWN_UP);
        let size = fill * height / (ITEM_SIZE * CUBE_HEIGHT);
        (ICON_TURN, ICON_TILT, size, 1.0)
    };
    ItemDraw {
        item,
        position: [
            at.x + at.w / 2.0,
            screen.1 as f32 - (at.y + at.h / 2.0),
            0.0,
        ],
        angle,
        climate: ICON_CLIMATE,
        light: [1.0, 0.0],
        tilt,
        scale: size,
        width,
    }
}

/// One item, as the shader reads it. Must match `Item` in `items.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    place: [f32; 4],
    climate: [f32; 4],
    light: [f32; 2],
    view: [f32; 3],
}

/// A pass of items: one for those in the world, one for the hotbar's.
pub struct ItemRenderer {
    pipeline: wgpu::RenderPipeline,
    /// A chunk origin at nothing, for group 1. The shader doesn't read it, but the layout
    /// has to be the chunk pipeline's: with the group left empty, nothing drawn after the
    /// chunks showed.
    origin: wgpu::BindGroup,
    /// Each block's mesh and how many vertices it has.
    meshes: HashMap<BlockId, (wgpu::Buffer, u32)>,
    /// This frame's items.
    instances: Option<wgpu::Buffer>,
    /// Which block each instance is, in order: like ones are together.
    order: Vec<BlockId>,
}

impl ItemRenderer {
    /// Builds the pipeline.
    ///
    /// * `device`: The GPU.
    /// * `camera_layout`: The layout of the camera's bind group (group 0).
    /// * `chunk_layout`: The layout of a chunk's origin (group 1).
    /// * `texture_layout`: The layout of the block textures' bind group (group 2).
    /// * `colour_format`: The format of what's drawn onto.
    pub fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        chunk_layout: &wgpu::BindGroupLayout,
        texture_layout: &wgpu::BindGroupLayout,
        colour_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Item Shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Item Pipeline Layout"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(chunk_layout),
                Some(texture_layout),
            ],
            immediate_size: 0,
        });
        let instance_attributes = wgpu::vertex_attr_array![
            6 => Float32x4, 7 => Float32x4, 8 => Float32x2, 9 => Float32x3
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Item Pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_item"),
                buffers: &[
                    Some(Vertex::layout()),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Instance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &instance_attributes,
                    }),
                ],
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
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                // Reverse-Z: nearer geometry has a larger depth value.
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let origin = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Item Origin"),
            contents: bytemuck::cast_slice(&[0.0f32; 4]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let origin = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Item Origin Bind Group"),
            layout: chunk_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: origin.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            origin,
            meshes: HashMap::new(),
            instances: None,
            order: Vec::new(),
        }
    }

    /// Call once a frame, before drawing.
    ///
    /// * `device`: The GPU.
    /// * `items`: The items to draw.
    pub fn update(&mut self, device: &wgpu::Device, items: &[ItemDraw]) {
        let mut sorted: Vec<&ItemDraw> = items.iter().collect();
        // Any order will do that puts like blocks together.
        let mut first = HashMap::new();
        for (i, item) in sorted.iter().enumerate() {
            first.entry(item.item).or_insert(i);
        }
        sorted.sort_by_key(|item| first[&item.item]);

        self.order = sorted.iter().map(|item| item.item).collect();
        for &block in &self.order {
            self.meshes.entry(block).or_insert_with(|| {
                let vertices = item_mesh(block);
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Item Mesh"),
                    contents: bytemuck::cast_slice(&vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                (buffer, vertices.len() as u32)
            });
        }
        let instances: Vec<Instance> = sorted
            .iter()
            .map(|item| Instance {
                place: [
                    item.position[0],
                    item.position[1],
                    item.position[2],
                    item.angle,
                ],
                climate: item.climate,
                light: item.light,
                view: [item.tilt, item.scale, item.width],
            })
            .collect();
        // A buffer can't be empty.
        self.instances = (!instances.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Item Instances"),
                contents: bytemuck::cast_slice(&instances),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
    }

    /// Draws inside a render pass with a depth buffer.
    ///
    /// * `pass`: The render pass.
    /// * `camera`, `textures`: The camera's and the block textures' bind groups.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        camera: &wgpu::BindGroup,
        textures: &wgpu::BindGroup,
    ) {
        let Some(instances) = &self.instances else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.origin, &[]);
        pass.set_bind_group(2, textures, &[]);
        pass.set_vertex_buffer(1, instances.slice(..));
        let mut start = 0;
        for run in self.order.chunk_by(|a, b| a == b) {
            let end = start + run.len() as u32;
            let (mesh, count) = &self.meshes[&run[0]];
            pass.set_vertex_buffer(0, mesh.slice(..));
            pass.draw(0..*count, start..end);
            start = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_full_slot_gets_an_icon_in_its_middle() {
        let mut hotbar = [None; 9];
        hotbar[4] = Some(crate::game::items::ItemStack {
            item: BlockId::Stone,
            count: 1,
        });
        let hud = HudSnapshot {
            hotbar,
            selected: 0,
            counts: true,
            tooltip: None,
            status: None,
        };
        let icons = hud_icons(&hud, (1920, 1080));
        assert_eq!(icons.len(), 1);
        assert_eq!(icons[0].position[0], 960.0, "the fifth slot of nine");
        assert!(icons[0].tilt > 0.0, "a cube is seen from above");
    }

    #[test]
    fn an_instance_is_tightly_packed() {
        assert_eq!(std::mem::size_of::<Instance>(), 52);
    }
}
