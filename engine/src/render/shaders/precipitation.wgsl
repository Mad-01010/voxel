// Falling rain and snow: an upright sheet in each column of blocks near the camera, turned to
// face it, with a streaky texture sliding down it.

// The front of block.wgsl's Camera: only what's used here.
struct Camera {
    view_proj: mat4x4<f32>,
    // x = daylight.
    sky: vec4<f32>,
    // xyz = camera position in the world.
    eye: vec4<f32>,
}
@group(0) @binding(0)
var<uniform> camera: Camera;

@group(1) @binding(0)
var textures: texture_2d_array<f32>;
@group(1) @binding(1)
var texture_sampler: sampler;

// One sheet (Sheet in precipitation.rs).
struct Sheet {
    // x, z = the middle of its column; y = its bottom, w = its top.
    @location(0) place: vec4<f32>,
    // How far the texture has slid: across, then down.
    @location(1) slide: vec2<f32>,
    // x = how solid it is, y = the block light on it (0 to 1).
    @location(2) look: vec2<f32>,
    @location(3) layer: u32,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) look: vec2<f32>,
    @interpolate(flat)
    @location(2) layer: u32,
}

// The texture is four blocks tall.
const REPEATS_PER_BLOCK: f32 = 0.25;

@vertex
fn vs_main(@builtin(vertex_index) i: u32, sheet: Sheet) -> VertexOutput {
    // Two triangles from the corners (0,0), (1,0), (0,1) and (0,1), (1,0), (1,1).
    var corners = array<vec2<f32>, 6>(
            vec2<f32>(0.0, 0.0),
            vec2<f32>(1.0, 0.0),
            vec2<f32>(0.0, 1.0),
            vec2<f32>(0.0, 1.0),
            vec2<f32>(1.0, 0.0),
            vec2<f32>(1.0, 1.0),
        );
    let corner = corners[i];
    // Square on to the line from the camera. (A column right at the camera is left out by
    // precipitation.rs, so there always is one.)
    let away = normalize(sheet.place.xz - camera.eye.xz);
    let across = vec2<f32>(-away.y, away.x) * (corner.x - 0.5);
    let y = mix(sheet.place.y, sheet.place.w, corner.y);
    let position = vec3<f32>(sheet.place.x + across.x, y, sheet.place.z + across.y);

    var out: VertexOutput;
    out.clip_position = camera.view_proj * vec4<f32>(position, 1.0);
    // v runs down the texture, so it runs down the world too.
    out.uv = vec2<f32>(corner.x, -y * REPEATS_PER_BLOCK) + sheet.slide;
    out.look = sheet.look;
    out.layer = sheet.layer;
    return out;
}

// As block.wgsl's.
const AMBIENT: f32 = 0.01;
const DARKEST: f32 = 0.035184372;
fn light_brightness(level: f32) -> f32 {
    return (pow(0.8, (1.0 - level) * 15.0) - DARKEST) / (1.0 - DARKEST);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let pixel = textureSample(textures, texture_sampler, in.uv, in.layer);
    // It's only drawn where the sky is open, so it has all of the sky's light.
    let light = mix(AMBIENT, 1.0, max(camera.sky.x, light_brightness(in.look.y)));
    return vec4<f32>(pixel.rgb * light, pixel.a * in.look.x);
}
