struct Camera {
    view_proj: mat4x4<f32>,
    // x = daylight, y = fog start, z = fog end, w = time of year (0 to 1, from the
    // start of January).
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
// TFC's colour maps, 256x256, read pixel by pixel (never filtered). Layers must match
// COLOUR_MAPS in texture_assets.rs.
@group(2) @binding(2)
var colour_maps: texture_2d_array<f32>;

// Must match the FLAG_* constants in appearance.rs.
const FLAG_TINT_BASE: u32 = 1u;
const FLAG_TINT_OVERLAY: u32 = 2u;
// The overlay is the grass-side mask, choosing between the base and the grass top.
const FLAG_HAS_OVERLAY: u32 = 4u;
// The overlay is a decal, drawn over the base by its own alpha (ores on rock).
const FLAG_DECAL: u32 = 8u;
// Far enough away, draw solid instead of cutting out the texture's holes (leaves).
const FLAG_SOLID_FAR: u32 = 16u;
// Where the fields above the flag bits start.
const FLAG_FACE_SHIFT: u32 = 5u;
const FLAG_COLOUR_SHIFT: u32 = 8u;
const FLAG_AUTUMN_SHIFT: u32 = 16u;

// Which colour map a tinted face uses: `ColourMap::index` in appearance.rs.
const COLOUR_GRASS: u32 = 0u;
const COLOUR_TALL_GRASS: u32 = 1u;
const COLOUR_EVERGREEN: u32 = 2u;
const COLOUR_SEASONAL: u32 = 3u;

// The colour map layers.
const MAP_GRASS: u32 = 0u;
const MAP_TALL_GRASS: u32 = 1u;
const MAP_FOLIAGE: u32 = 2u;
const MAP_FOLIAGE_FALL: u32 = 3u;

// Packed small: see vertex.rs. Must match its constants.
const POSITION_SCALE: f32 = 64.0;
const POSITION_OFFSET: f32 = 1.0;
const UV_SCALE: f32 = 4096.0;
const TEMPERATURE_MIN: f32 = -40.0;
const TEMPERATURE_MAX: f32 = 40.0;
const MAX_RAINFALL: f32 = 500.0;

struct VertexInput {
    // x, y, z in 64ths of a block, offset by one block. w unused.
    @location(0) position: vec4<u32>,
    // u, v in 4096ths.
    @location(1) uv: vec2<u32>,
    // x = the base texture's layer, y = the overlay's.
    @location(2) layers: vec2<u32>,
    // Each 0..1 (Unorm8x4): temperature, rainfall, rain variance, unused.
    @location(3) climate: vec4<f32>,
    @location(4) flags: u32,
    // [sky, block, ao, unused], each 0..1 (Unorm8x4). Smooth, so NOT flat.
    @location(5) light: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // Integers can't be interpolated, so they must be marked flat.
    @interpolate(flat)
    @location(1) layer: u32,
    @interpolate(flat)
    @location(2) overlay_layer: u32,
    // Temperature (°C), rainfall (mm), rain variance (-1 to 1). Interpolated, so colours
    // blend smoothly across a face and from block to block.
    @location(3) climate: vec3<f32>,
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
    // Unpack, then chunk-local position -> world position, THEN the camera matrix.
    let local = vec3<f32>(in.position.xyz) / POSITION_SCALE - POSITION_OFFSET;
    let world_position = local + chunk.origin.xyz;
    out.clip_position = camera.view_proj * vec4<f32>(world_position, 1.0);
    out.uv = vec2<f32>(in.uv) / UV_SCALE;
    out.layer = in.layers.x;
    out.overlay_layer = in.layers.y;
    out.climate = vec3<f32>(
            mix(TEMPERATURE_MIN, TEMPERATURE_MAX, in.climate.x),
            in.climate.y * MAX_RAINFALL,
            in.climate.z * 2.0 - 1.0,
        );
    out.flags = in.flags;
    out.light = in.light;
    out.world_position = world_position;
    return out;
}

const LAYER_GRASS_TOP: u32 = 2u;
// How many texels across every block texture is (TEXTURE_SIZE in texture.rs).
const TEXTURE_TEXELS: f32 = 16.0;
// How many texels a pixel must cover before FLAG_SOLID_FAR faces stop cutting holes.
// Lower switches closer to the camera; raise it if you can see the switch happen.
const SOLID_FAR_TEXELS: f32 = 2.0;

// Floor under all light, so a cell with no light at all isn't pure black.
// Set to 0.0 for fully dark caves.
const AMBIENT: f32 = 0.01;
const DARKEST: f32 = 0.035184372;

// `level` is light / 15, i.e. 0..1 as the vertex stores it.
fn light_brightness(level: f32) -> f32 {
    return (pow(0.8, (1.0 - level) * 15.0) - DARKEST) / (1.0 - DARKEST);
}

fn face_shade(face: u32) -> f32 {
    var shades = array<f32, 6>(0.33, 0.33, 1.0, 0.22, 0.61, 0.61);
    return shades[face];
}

fn ao_shade(ao: f32) -> f32 {
    return pow(mix(0.4, 1.0, ao), 2.2);
}

// ---- colours from the climate (TFC's TFCColors) ----

// One pixel of a colour map, already linear (the texture is sRGB).
fn colour_map(layer: u32, x: i32, y: i32) -> vec3<f32> {
    return textureLoad(colour_maps, vec2<i32>(clamp(x, 0, 255), clamp(y, 0, 255)), layer, 0).rgb;
}

// The row for a rainfall: wet at the top (TFC's `255 - groundwater * 255 / 500`).
fn rainfall_row(rainfall: f32) -> i32 {
    return 255 - clamp(i32(rainfall * 255.0 / 500.0), 0, 255);
}

// TFC's getClimateColor: temperature along x (-20 to 30 °C, hot on the left),
// rainfall up y.
fn climate_colour(layer: u32, temperature: f32, rainfall: f32) -> vec3<f32> {
    let x = 255 - clamp(i32((temperature + 20.0) * 255.0 / 50.0), 0, 255);
    return colour_map(layer, x, rainfall_row(rainfall));
}

// An sRGB byte colour (0xRRGGBB) as linear RGB.
fn srgb_hex(hex: u32) -> vec3<f32> {
    let c = vec3<f32>(f32((hex >> 16u) & 255u), f32((hex >> 8u) & 255u), f32(hex & 255u)) / 255.0;
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// A number from 0 to 127 for a block, different for each `salt`: TFC fuzzes the
// seasons per block with these, so a tree's leaves don't all turn on the same day.
fn block_hash(block: vec3<i32>, salt: u32) -> i32 {
    var h =
        (bitcast<u32>(block.x) * 73856093u) ^ (bitcast<u32>(block.y) * 19349663u)
        ^ (bitcast<u32>(block.z) * 83492791u) ^ (salt * 2654435761u);
    h = (h ^ (h >> 13u)) * 1540483477u;
    h = h ^ (h >> 15u);
    return i32(h & 127u);
}

// TFC's getGreenSeasonFoliageColor: mid-summer green, darker where it's wetter.
fn green_season(rainfall: f32) -> vec3<f32> {
    return colour_map(MAP_FOLIAGE, 127, rainfall_row(rainfall));
}

// TFC's getSeasonalFoliageColor, for leaves that change: green through spring and
// summer, the species' autumn colours, then winter brown. How long the green season
// lasts depends on the temperature, or in warm places on how dry the dry season is.
// Warm places with rain all year stay green. Assumes the northern hemisphere.
//
// * `climate`: temperature, rainfall, rain variance.
// * `row`: the species' row in the autumn map.
// * `block`: which block, for the per-block fuzz.
fn seasonal_colour(climate: vec3<f32>, row: u32, block: vec3<i32>) -> vec3<f32> {
    var temperature = climate.x;
    let rainfall = climate.y;
    var rain_variance = climate.z;
    // Blur the edges of the evergreen bands a little, block by block.
    if (temperature > 11.7 && temperature < 12.8)
        || (rain_variance > 0.38 && rain_variance < 0.42) {
        let h = f32(block_hash(block, 1u) - 63);
        temperature += h / 4000.0;
        rain_variance += h / 60000.0;
    }
    let variance = abs(rain_variance);
    if temperature > 12.0 && variance < 0.4 {
        return green_season(rainfall);
    }

    var x: f32;
    var season_offset = 0.0;
    if temperature <= 12.0 {
        // A 2.5-month summer at -20 °C, a 12-month one at 15 °C.
        x = 1.25 * max(temperature, -20.0) + 7.6;
    } else {
        // Warm: the leaves fall in the dry season, if it's dry enough.
        let min_rain = rainfall * (1.0 - variance);
        if variance > 0.4 && temperature > 12.5 && min_rain <= 120.0 {
            if rain_variance < 0.0 {
                season_offset = 0.5;
            }
            x = -0.2604 * (0.4 - variance) * (120.0 - min_rain) + 18.75 + 5.3;
        } else {
            return green_season(rainfall);
        }
    }

    let cubed = x * x * x / 4096.0;
    let squared = x * x / 256.0;
    let fuzz = f32(block_hash(block, 2u) - 63) / 4096.0;
    let time = fract(1.0 + camera.sky.w + season_offset + fuzz);
    let autumn_start = (cubed - squared + 8.5) / 12.0;
    let autumn_end = (cubed - squared + 10.5) / 12.0;
    let winter = srgb_hex(0x7c592bu);

    if time > autumn_end {
        return winter;
    }
    if time > autumn_start {
        let progress = 255.0 * (time - autumn_start) / (autumn_end - autumn_start)
            + f32(block_hash(block, 3u) - 63);
        return colour_map(MAP_FOLIAGE_FALL, i32(clamp(progress, 0.0, 255.0)), i32(row));
    }
    let spring_start = 1.0 - autumn_end;
    if time > spring_start {
        let progress = clamp(
                i32(255.0 * (time - spring_start) / (autumn_start - spring_start)),
                0,
                255,
            );
        return colour_map(MAP_FOLIAGE, progress, rainfall_row(rainfall));
    }
    return winter;
}

// The tint for a face, from its colour map.
fn tint_colour(mode: u32, row: u32, climate: vec3<f32>, block: vec3<i32>) -> vec3<f32> {
    switch mode {
        case COLOUR_TALL_GRASS { return climate_colour(MAP_TALL_GRASS, climate.x, climate.y); }
        case COLOUR_EVERGREEN { return climate_colour(MAP_FOLIAGE, climate.x, climate.y); }
        case COLOUR_SEASONAL { return seasonal_colour(climate, row, block); }
        default { return climate_colour(MAP_GRASS, climate.x, climate.y); }
    }
}

// The way each face points, by face index (PosX, NegX, PosY, NegY, PosZ, NegZ).
fn face_normal(face: u32) -> vec3<f32> {
    var normals = array<vec3<f32>, 6>(
            vec3<f32>(1.0, 0.0, 0.0),
            vec3<f32>(-1.0, 0.0, 0.0),
            vec3<f32>(0.0, 1.0, 0.0),
            vec3<f32>(0.0, -1.0, 0.0),
            vec3<f32>(0.0, 0.0, 1.0),
            vec3<f32>(0.0, 0.0, -1.0),
        );
    return normals[face];
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(block_textures, block_sampler, in.uv, in.layer);
    // The overlay texture: the grass-side mask, an ore decal, or (with neither flag) the
    // base again, unused.
    let overlay = textureSample(block_textures, block_sampler, in.uv, in.overlay_layer);

    let face = (in.flags >> FLAG_FACE_SHIFT) & 7u;
    // The block this fragment belongs to: half a block back from the face, inside it.
    let block = vec3<i32>(floor(in.world_position - 0.5 * face_normal(face)));
    let tint = tint_colour(
            (in.flags >> FLAG_COLOUR_SHIFT) & 3u,
            (in.flags >> FLAG_AUTUMN_SHIFT) & 255u,
            in.climate,
            block,
        );

    let tint_base = select(vec3<f32>(1.0), tint, (in.flags & FLAG_TINT_BASE) != 0u);
    let tint_over = select(vec3<f32>(1.0), tint, (in.flags & FLAG_TINT_OVERLAY) != 0u);

    // grass_side_mask.png is black (0.0) on the grass skirt and white (1.0) elsewhere.
    let grass_mask = 1.0 - overlay.r;
    let has_overlay = select(0.0, 1.0, (in.flags & FLAG_HAS_OVERLAY) != 0u);
    let is_decal = select(0.0, 1.0, (in.flags & FLAG_DECAL) != 0u);

    let base_colour = base.rgb * tint_base;

    // Sample the grayscale grass top texture and apply the overlay tint so it matches the top face.
    let grass_top_tex = textureSample(block_textures, block_sampler, in.uv, LAYER_GRASS_TOP).rgb;

    // How many texels this pixel spans. Past a couple, a leaf texture's holes are
    // smaller than a pixel and flicker as the camera moves, so leaves stop cutting
    // them out and draw the mip's averaged colour solid instead. Derivatives must be
    // taken before any discard (the GPU works them out across 2x2 pixel quads).
    let texel_uv = in.uv * TEXTURE_TEXELS;
    let texels_per_pixel = max(length(dpdx(texel_uv)), length(dpdy(texel_uv)));
    let solid_far = (in.flags & FLAG_SOLID_FAR) != 0u && texels_per_pixel > SOLID_FAR_TEXELS;
    // A decal can draw where the base is see-through (fountain grass's seed heads stand
    // above its blades), so what's kept is wherever either is.
    let coverage = max(base.a, overlay.a * is_decal);
    if coverage < 0.5 && !solid_far {
        discard;
    }
    let overlay_colour = grass_top_tex * tint_over;

    // Sky and block light never add: the brighter of the two lights the face.
    // Only sky light dims with the time of day.
    let sky = light_brightness(in.light.x) * camera.sky.x;
    let block_light = light_brightness(in.light.y);
    let light = mix(AMBIENT, 1.0, max(sky, block_light));

    // The grass skirt first (if any), then a decal over the top by its alpha (if any).
    let masked = mix(base_colour, overlay_colour, grass_mask * has_overlay);
    let surface = mix(masked, overlay.rgb * tint_over, overlay.a * is_decal);

    let colour = surface * face_shade(face) * ao_shade(in.light.z) * light;

    // Fade distant terrain into the horizon colour: none before `start`, complete at
    // `end`. The game guarantees start < end, so the division is safe.
    let eye_distance = distance(in.world_position, camera.eye.xyz);
    let fog = clamp((eye_distance - camera.sky.y) / (camera.sky.z - camera.sky.y), 0.0, 1.0);

    // Solid-from-afar faces are fully opaque, whatever the texture's alpha there.
    let alpha = select(coverage, 1.0, solid_far);
    return vec4<f32>(mix(colour, camera.fog_colour.xyz, fog), alpha);
}
