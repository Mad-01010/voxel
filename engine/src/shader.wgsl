struct Camera {
    view_proj: mat4x4<f32>,
    // x = daylight, y = fog start, z = fog end. w unused.
    sky: vec4<f32>,
    // xyz = camera position in the world. w unused.
    eye: vec4<f32>,
    // rgb = colour distant terrain fades to. w unused.
    fog_colour: vec4<f32>,
}
@group(0) @binding(0)
var<uniform> camera: Camera;

struct ChunkUniform {
    origin: vec4<f32>,
}
@group(1) @binding(0)
var<uniform> chunk: ChunkUniform;

@group(2) @binding(0)
var block_textures: texture_2d_array<f32>;
@group(2) @binding(1)
var block_sampler: sampler;

// Must match the FLAG_* constants in appearance.rs.
const FLAG_TINT_BASE: u32 = 1u;
const FLAG_TINT_OVERLAY: u32 = 2u;
const FLAG_HAS_OVERLAY: u32 = 4u;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) layer: u32,
    @location(3) overlay_layer: u32,
    @location(4) tint: vec3<f32>,
    @location(5) flags: u32,
    // [sky, block, ao, unused], each 0..1 (Unorm8x4). Smooth, so NOT flat.
    @location(6) light: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // Integers can't be interpolated, so they must be marked flat.
    @interpolate(flat)
    @location(1) layer: u32,
    @interpolate(flat)
    @location(2) overlay_layer: u32,
    @location(3) tint: vec3<f32>,
    @interpolate(flat)
    @location(4) flags: u32,
    // Interpolated across the face: this is what makes the AO gradient.
    @location(5) light: vec4<f32>,
    // Interpolated, so the fragment shader can measure its true distance from the
    // camera (a per-vertex distance would be wrong across large triangles).
    @location(6) world_position: vec3<f32>,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    // Chunk-local position -> world position, THEN the camera matrix.
    let world_position = in.position + chunk.origin.xyz;
    out.clip_position = camera.view_proj * vec4<f32>(world_position, 1.0);
    out.uv = in.uv;
    out.layer = in.layer;
    out.overlay_layer = in.overlay_layer;
    out.tint = in.tint;
    out.flags = in.flags;
    out.light = in.light;
    out.world_position = world_position;
    return out;
}

const LAYER_GRASS_TOP: u32 = 2u;
const FLAG_FACE_SHIFT: u32 = 3u;

// Floor under all light, so a cell with no light at all isn't pure black.
// Set to 0.0 for fully dark caves.
const AMBIENT: f32 = 0.05;

// `level` is light / 15, i.e. 0..1 as the vertex stores it.
fn light_brightness(level: f32) -> f32 {
    return pow(0.8, (1.0 - level) * 15.0);
}

fn face_shade(face: u32) -> f32 {
    var shades = array<f32, 6>(0.33, 0.33, 1.0, 0.22, 0.61, 0.61);
    return shades[face];
}

fn ao_shade(ao: f32) -> f32 {
    return pow(mix(0.4, 1.0, ao), 2.2);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(block_textures, block_sampler, in.uv, in.layer);
    let mask = textureSample(block_textures, block_sampler, in.uv, in.overlay_layer);

    let tint_base = select(vec3<f32>(1.0), in.tint, (in.flags & FLAG_TINT_BASE) != 0u);
    let tint_over = select(vec3<f32>(1.0), in.tint, (in.flags & FLAG_TINT_OVERLAY) != 0u);

    // grass_side_mask.png is black (0.0) on the grass skirt and white (1.0) elsewhere.
    let grass_mask = 1.0 - mask.r;
    let has_overlay = select(0.0, 1.0, (in.flags & FLAG_HAS_OVERLAY) != 0u);

    let base_colour = base.rgb * tint_base;

    // Sample the grayscale grass top texture and apply the overlay tint so it matches the top face.
    let grass_top_tex = textureSample(block_textures, block_sampler, in.uv, LAYER_GRASS_TOP).rgb;
    let overlay_colour = grass_top_tex * tint_over;

    let face = (in.flags >> FLAG_FACE_SHIFT) & 7u;

    // Sky and block light never add: the brighter of the two lights the face.
    // Only sky light dims with the time of day.
    let sky = light_brightness(in.light.x) * camera.sky.x;
    let block = light_brightness(in.light.y);
    let light = mix(AMBIENT, 1.0, max(sky, block));

    let colour =
        mix(base_colour, overlay_colour, grass_mask * has_overlay) * face_shade(face)
        * ao_shade(in.light.z) * light;

    // Fade distant terrain into the horizon colour: none before `start`, complete at
    // `end`. The game guarantees start < end, so the division is safe.
    let eye_distance = distance(in.world_position, camera.eye.xyz);
    let fog = clamp((eye_distance - camera.sky.y) / (camera.sky.z - camera.sky.y), 0.0, 1.0);

    return vec4<f32>(mix(colour, camera.fog_colour.xyz, fog), base.a);
}
