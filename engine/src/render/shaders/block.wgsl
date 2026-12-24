struct Camera {
    view_proj: mat4x4<f32>,
    // x = daylight, y = fog start, z = fog end, w = time of year (0 to 1, from the
    // start of January).
    sky: vec4<f32>,
    // xyz = camera position in the world. w = seconds since the renderer started,
    // wrapped at CLOCK_WRAP (render/mod.rs).
    eye: vec4<f32>,
    // rgb = colour distant terrain fades to. w = how warm the time of year is in the northern
    // hemisphere, -1 to 1.
    fog_colour: vec4<f32>,
    // view_proj for positions relative to the camera (position - eye): no big translation,
    // so far from the origin thin layers (morning glory's 0.05 px) keep their depth order.
    relative_view_proj: mat4x4<f32>,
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
const FLAG_FLOW_SHIFT: u32 = 10u;
const FLAG_AUTUMN_SHIFT: u32 = 16u;
// Which animation a face shows (appearance.rs): none, still water, flowing water or lava.
const FLAG_WATER_SHIFT: u32 = 24u;
const WATER_STILL: u32 = 1u;
const WATER_FLOWING: u32 = 2u;
const WATER_LAVA: u32 = 3u;
// A face of spring water (appearance.rs), and its colour: TFC's 0x4ECBD7, in linear light.
const FLAG_SPRING: u32 = 67108864u;
const SPRING_TINT: vec3<f32> = vec3<f32>(0.0762, 0.5972, 0.6795);
// Each water animation's frames, as layers in a row from the one the face names
// (the strips in assets/textures/water; texture.rs's WATER_FRAMES). How long each shows
// is from their .mcmeta: still water 2 ticks, flowing water 1 tick.
// CLOCK_WRAP divided by either must be a whole number of loops. STILL_BLEND is 1.0 to
// fade still water from frame to frame (the .mcmeta's `interpolate`), 0.0 not to.
const WATER_FRAMES: u32 = 32u;
const STILL_BLEND: f32 = 0.0;
const STILL_FRAME_SECONDS: f32 = 0.1;
const FLOW_FRAME_SECONDS: f32 = 0.05;
// Lava's frames, laid out the same way (assets/textures/lava.png; texture.rs's LAVA_FRAMES).
const LAVA_FRAMES: u32 = 32u;
const LAVA_FRAME_SECONDS: f32 = 0.2;

// A face's flow index (`Flow` in worldgen's flow.rs): 0 to 15 anticlockwise from east,
// 16 for none.
const FLOW_NONE: u32 = 16u;
// The top face's index (Face::PosY).
const FACE_POS_Y: u32 = 2u;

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
// TFC's water colours (TFCColors.getWaterColor), by temperature and rainfall.
const MAP_WATER: u32 = 4u;

// Packed small: see vertex.rs. Must match its constants.
const POSITION_SCALE: f32 = 2048.0;
const POSITION_OFFSET: f32 = 4.0;
const SECTION_HEIGHT: f32 = 16.0;
const UV_SCALE: f32 = 4096.0;
const TEMPERATURE_MIN: f32 = -40.0;
const TEMPERATURE_MAX: f32 = 40.0;
const MAX_RAINFALL: f32 = 500.0;

struct VertexInput {
    // x, y, z in 2048ths of a block inside the section, offset by four blocks. w is the
    // vertical section index (multiplied by SECTION_HEIGHT).
    @location(0) position: vec4<u32>,
    // u, v in 4096ths.
    @location(1) uv: vec2<u32>,
    // x = the base texture's layer, y = the overlay's.
    @location(2) layers: vec2<u32>,
    // Each 0..1 (Unorm8x4): temperature, rainfall, rain variance, base groundwater.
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
    // The year's averages: temperature at sea level (°C), rainfall (mm), rain variance (-1 to
    // 1), and the groundwater rivers add (mm). Interpolated, so colours blend smoothly across a
    // face and from block to block.
    @location(3) climate: vec4<f32>,
    @interpolate(flat)
    @location(4) flags: u32,
    // Interpolated across the face: this is what makes the AO gradient.
    @location(5) light: vec4<f32>,
    // Interpolated, so the fragment shader can measure its true distance from the
    // camera (a per-vertex distance would be wrong across large triangles).
    @location(6) world_position: vec3<f32>,
    // For still water, how far it is from this frame (`layer`) to the next
    // (`overlay_layer`), 0 to 1; 0 for everything else.
    @interpolate(flat)
    @location(7) frame_blend: f32,
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    // Unpack, add the section's vertical offset, then chunk-local -> world position,
    // THEN the camera matrix.
    let local = vec3<f32>(in.position.xyz) / POSITION_SCALE - POSITION_OFFSET
        + vec3<f32>(0.0, f32(in.position.w) * SECTION_HEIGHT, 0.0);
    let world_position = local + chunk.origin.xyz;
    out.clip_position = camera.relative_view_proj * vec4<f32>(world_position - camera.eye.xyz, 1.0);
    out.uv = vec2<f32>(in.uv) / UV_SCALE;
    // A river's surface: the flowing texture turned along the flow (TFC's river water,
    // drawn as Minecraft draws flowing water's top). Its coordinates come from the
    // world position, so they join up from block to block and chunk to chunk, and the
    // sampler repeats the texture every block.
    let flow = (in.flags >> FLAG_FLOW_SHIFT) & 31u;
    let face = (in.flags >> FLAG_FACE_SHIFT) & 7u;
    if flow != FLOW_NONE && face == FACE_POS_Y {
        let angle = f32(flow) * 0.39269908; // pi / 8
        // Downstream, and across it, in the world's x and z (north is -z).
        let down = vec2<f32>(cos(angle), -sin(angle));
        let across = vec2<f32>(-down.y, down.x);
        // The texture's v runs downstream: each frame moves the pattern a texel
        // towards +v, so it moves with the water.
        out.uv = vec2<f32>(dot(world_position.xz, across), dot(world_position.xz, down));
    }
    out.layer = in.layers.x;
    out.overlay_layer = in.layers.y;
    out.frame_blend = 0.0;
    // Water's animations: the face names frame 0, and the clock picks the frame. Still
    // water blends into the next frame, which goes in the overlay slot (water faces
    // have no overlay of their own).
    let water = (in.flags >> FLAG_WATER_SHIFT) & 3u;
    if water == WATER_STILL {
        let t = camera.eye.w / STILL_FRAME_SECONDS;
        let frame = u32(floor(t)) % WATER_FRAMES;
        out.layer = in.layers.x + frame;
        out.overlay_layer = in.layers.x + (frame + 1u) % WATER_FRAMES;
        out.frame_blend = fract(t) * STILL_BLEND;
    } else if water == WATER_FLOWING {
        out.layer = in.layers.x + u32(floor(camera.eye.w / FLOW_FRAME_SECONDS)) % WATER_FRAMES;
    } else if water == WATER_LAVA {
        out.layer = in.layers.x + u32(floor(camera.eye.w / LAVA_FRAME_SECONDS)) % LAVA_FRAMES;
    }
    out.climate = vec4<f32>(
            mix(TEMPERATURE_MIN, TEMPERATURE_MAX, in.climate.x),
            in.climate.y * MAX_RAINFALL,
            in.climate.z * 2.0 - 1.0,
            in.climate.w * MAX_RAINFALL,
        );
    out.flags = in.flags;
    out.light = in.light;
    out.world_position = world_position;
    return out;
}

const LAYER_GRASS_TOP: u32 = 1u;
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

// TFC's Helpers.triangle, from -1 to 1 and back once a turn: 0 at 0, going up.
fn triangle(turns: f32) -> f32 {
    return abs(4.0 * turns + 1.0 - 4.0 * floor(turns + 0.75)) - 1.0;
}

// The same as world/climate.rs: how far the poles are from the equators, how far the year swings
// there, and sea level in this world's y.
const TEMPERATURE_SCALE: f32 = 20000.0;
const SEASONAL_SWING: f32 = 18.0;
const SEA_LEVEL: f32 = 127.0;
const TFC_Y_OFFSET: f32 = 64.0;

// The temperature this time of year at a height (TFC's getInstantTemperature, less its swing
// from day to day, which would have the whole landscape changing colour by the hour).
//
// * `average`: the year's average at sea level.
// * `y`, `z`: where, in the world.
fn temperature_now(average: f32, y: f32, z: f32) -> f32 {
    let height = y - TFC_Y_OFFSET;
    let sea = SEA_LEVEL - TFC_Y_OFFSET;
    if height <= 0.0 {
        // Towards the lava's warmth.
        return mix(15.0, average, clamp(height / 64.0 + 1.0, 0.0, 1.0));
    }
    let north = -triangle((z - TEMPERATURE_SCALE / 2.0) / (4.0 * TEMPERATURE_SCALE));
    let month = camera.fog_colour.w * SEASONAL_SWING * north;
    let cooler = clamp((height - sea) * 0.16225, 0.0, 17.822);
    return average - cooler + month * min(height / sea, 1.0);
}

// The groundwater this time of year (TFC's getInstantGroundwater).
fn groundwater_now(climate: vec4<f32>) -> f32 {
    let rain = climate.y * (1.0 + climate.z * triangle(camera.sky.w + 0.75));
    return clamp(climate.w + rain, 0.0, 1000.0);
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
// * `climate`: temperature, rainfall, rain variance, base groundwater: the year's averages.
// * `groundwater`: this time of year's.
// * `row`: the species' row in the autumn map.
// * `block`: which block, for the per-block fuzz.
fn seasonal_colour(
    climate: vec4<f32>,
    groundwater: f32,
    row: u32,
    block: vec3<i32>,
) -> vec3<f32> {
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
        return green_season(groundwater);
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
            return green_season(groundwater);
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
        return colour_map(MAP_FOLIAGE, progress, rainfall_row(groundwater));
    }
    return winter;
}

// The tint for a face, from its colour map. `position` is where it is in the world.
fn tint_colour(
    mode: u32,
    row: u32,
    climate: vec4<f32>,
    position: vec3<f32>,
    block: vec3<i32>,
) -> vec3<f32> {
    let groundwater = groundwater_now(climate);
    if mode == COLOUR_SEASONAL {
        return seasonal_colour(climate, groundwater, row, block);
    }
    let temperature = temperature_now(climate.x, position.y, position.z);
    switch mode {
        case COLOUR_TALL_GRASS { return climate_colour(MAP_TALL_GRASS, temperature, groundwater); }
        case COLOUR_EVERGREEN { return climate_colour(MAP_FOLIAGE, temperature, groundwater); }
        default { return climate_colour(MAP_GRASS, temperature, groundwater); }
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
    // The overlay texture: the grass-side mask, an ore decal, still water's next frame,
    // or (with none of those) the base again, unused.
    let overlay = textureSample(block_textures, block_sampler, in.uv, in.overlay_layer);
    // Still water fades from one frame into the next (frame_blend is 0 for the rest).
    let base = mix(
            textureSample(block_textures, block_sampler, in.uv, in.layer),
            overlay,
            in.frame_blend,
        );

    let face = (in.flags >> FLAG_FACE_SHIFT) & 7u;
    // The block this fragment belongs to: half a block back from the face, inside it.
    let block = vec3<i32>(floor(in.world_position - 0.5 * face_normal(face)));
    var tint: vec3<f32>;
    if (in.flags & FLAG_SPRING) != 0u {
        tint = SPRING_TINT;
    } else if ((in.flags >> FLAG_WATER_SHIFT) & 3u) != 0u {
        // TFC tints water (Minecraft's grey textures) from its own map.
        // At sea level, however high the water is.
        tint = climate_colour(
                MAP_WATER,
                temperature_now(in.climate.x, SEA_LEVEL, in.world_position.z),
                groundwater_now(in.climate),
            );
    } else {
        tint = tint_colour(
                (in.flags >> FLAG_COLOUR_SHIFT) & 3u,
                (in.flags >> FLAG_AUTUMN_SHIFT) & 255u,
                in.climate,
                in.world_position,
                block,
            );
    }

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

    // Fade distant terrain into the horizon colour: none before `start`, complete at
    // `end`. The game guarantees start < end, so the division is safe.
    let eye_distance = distance(in.world_position, camera.eye.xyz);

    let colour = surface * face_shade(face) * ao_shade(in.light.z) * light;
    let fog = clamp((eye_distance - camera.sky.y) / (camera.sky.z - camera.sky.y), 0.0, 1.0);

    // Solid-from-afar faces are fully opaque, whatever the texture's alpha there.
    let alpha = select(coverage, 1.0, solid_far);
    return vec4<f32>(mix(colour, camera.fog_colour.xyz, fog), alpha);
}
