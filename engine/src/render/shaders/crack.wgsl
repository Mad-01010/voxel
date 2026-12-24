// The cracks over the block being broken: the block's own faces again, with one of the crack
// pictures on them, blended over what's drawn.

// The front of block.wgsl's Camera: only what's used here.
struct Camera {
    view_proj: mat4x4<f32>,
}
@group(0) @binding(0)
var<uniform> camera: Camera;

@group(1) @binding(0)
var cracks: texture_2d_array<f32>;
@group(1) @binding(1)
var crack_sampler: sampler;

// The blocks' textures, to leave out the see-through parts of the block's faces.
@group(1) @binding(2)
var block_textures: texture_2d_array<f32>;

// No decal: matches `NO_DECAL` in ui/crack.rs.
const NO_DECAL: u32 = 0xffffffffu;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) layer: u32,
    @location(3) block_uv: vec2<f32>,
    @location(4) block_layer: u32,
    @location(5) decal_layer: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @interpolate(flat)
    @location(1) layer: u32,
    @location(2) block_uv: vec2<f32>,
    @interpolate(flat)
    @location(3) block_layer: u32,
    @interpolate(flat)
    @location(4) decal_layer: u32,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    // Positions are already in world space (see crack_vertices).
    out.clip_position = camera.view_proj * vec4<f32>(in.position, 1.0);
    // Drawn as if a touch nearer than the block's faces, which they lie on (reverse-Z).
    out.clip_position.z *= 1.001;
    out.uv = in.uv;
    out.layer = in.layer;
    out.block_uv = in.block_uv;
    out.block_layer = in.block_layer;
    out.decal_layer = in.decal_layer;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Level 0, sampled before any discard: a block in reach is never small on screen.
    var alpha = textureSampleLevel(block_textures, crack_sampler, in.block_uv, in.block_layer, 0.0).a;
    if in.decal_layer != NO_DECAL {
        let decal = textureSampleLevel(block_textures, crack_sampler, in.block_uv, in.decal_layer, 0.0);
        alpha = max(alpha, decal.a);
    }
    let crack = textureSample(cracks, crack_sampler, in.uv, in.layer);
    if alpha < 0.5 {
        discard;
    }
    return crack;
}
