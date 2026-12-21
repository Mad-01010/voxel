// The cracks over the block being broken: a box a hair bigger than the block, with one of the
// crack pictures on each face, blended over what's drawn.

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

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) layer: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @interpolate(flat)
    @location(1) layer: u32,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    // Positions are already in world space (see crack_vertices).
    out.clip_position = camera.view_proj * vec4<f32>(in.position, 1.0);
    out.uv = in.uv;
    out.layer = in.layer;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(cracks, crack_sampler, in.uv, in.layer);
}
