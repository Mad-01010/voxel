struct Screen {
    // Window size in pixels. Padded to 16 bytes, like any uniform.
    size: vec2<f32>,
    _pad: vec2<f32>,
}
@group(0) @binding(0)
var<uniform> screen: Screen;

@group(1) @binding(0)
var block_textures: texture_2d_array<f32>;
@group(1) @binding(1)
var block_sampler: sampler;

// Must match SOLID in ui.rs.
const SOLID: u32 = 0xFFFFFFFFu;

// Must match UiVertex in ui.rs, field for field.
struct VertexInput {
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
    @location(3) layer: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    // Integers can't be interpolated, so they must be marked flat.
    @interpolate(flat)
    @location(2) layer: u32,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    // Pixels (origin top-left, y down) to clip space (origin centre, y up, -1..1).
    let ndc = vec2<f32>(
            in.position.x / screen.size.x * 2.0 - 1.0,
            1.0 - in.position.y / screen.size.y * 2.0,
        );
    var out: VertexOutput;
    out.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = in.uv;
    out.colour = in.colour;
    out.layer = in.layer;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // textureSample must run in uniform control flow, and an `if` on the layer isn't
    // (the compiler can't prove every pixel agrees). So sample always, with a safe
    // layer, and pick the result with `select`, which is branch-free.
    let is_solid = in.layer == SOLID;
    let layer = select(in.layer, 0u, is_solid);
    let texel = textureSample(block_textures, block_sampler, in.uv, layer);
    return select(texel * in.colour, in.colour, is_solid);
}
