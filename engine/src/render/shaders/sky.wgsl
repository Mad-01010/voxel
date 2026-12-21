struct Sky {
    inv_view_proj: mat4x4<f32>,
    // xyz = unit direction to the sun, w = daylight (0..1).
    sun: vec4<f32>,
    // xyz = sky colour straight up, linear RGB. w = how clear it is (0..1): clouds hide the
    // sun, moon and stars.
    zenith: vec4<f32>,
    // xyz = sky colour at the horizon, linear RGB. w unused.
    horizon: vec4<f32>,
}
@group(0) @binding(0)
var<uniform> sky: Sky;
@group(0) @binding(1)
var sun_texture: texture_2d<f32>;
@group(0) @binding(2)
var sky_sampler: sampler;
@group(0) @binding(3)
var moon_texture: texture_2d<f32>;

// Half-width of the sun and moon squares, as a fraction of the distance to them.
// Vanilla's are roughly 0.15 and 0.10. The textures have no empty border, so these
// are the real sizes.
const SUN_SIZE: f32 = 0.25;
const MOON_SIZE: f32 = 0.15;

// Stars live on a grid this many cells across a unit sphere. Higher = smaller, more of them.
const STAR_GRID: f32 = 300.0;
// Fraction of cells that hold a star. Stars are found within 1.5 cells of the sphere,
// so there are about 1.7M candidate cells: 0.999 gives roughly 1700 stars.
const STAR_THRESHOLD: f32 = 0.999;
// A star's radius, in grid cells. 0.35 is about one pixel at 1080p. It's never drawn
// smaller than the pixel size, so tiny stars don't flicker.
const STAR_RADIUS: f32 = 0.35;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    // World-space view direction. NOT unit length after interpolation: normalise it.
    @location(0) dir: vec3<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertexOutput {
    // One oversized triangle covering the screen: (-1,-1), (3,-1), (-1,3).
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;

    // Unproject the same pixel at the near plane (z = 0) and the far plane (z = 1);
    // the difference is the ray's direction in the world. The ray direction is a
    // straight-line function of the pixel position, so interpolating it between the
    // three vertices is exact.
    let near = sky.inv_view_proj * vec4<f32>(xy, 0.0, 1.0);
    let far = sky.inv_view_proj * vec4<f32>(xy, 1.0, 1.0);

    var out: VertexOutput;
    out.clip_position = vec4<f32>(xy, 1.0, 1.0);
    out.dir = far.xyz / far.w - near.xyz / near.w;
    return out;
}

// Cheap hash of an integer cell to a number in 0..1. Used to pick which cells hold stars.
// WGSL requires brackets whenever a bitwise operator is mixed with another operator.
fn hash(p: vec3<i32>) -> f32 {
    let q = vec3<u32>(p);
    var h = (q.x * 73856093u) ^ (q.y * 19349663u) ^ (q.z * 83492791u);
    h = (h ^ (h >> 13u)) * 1274126177u;
    return f32(h ^ (h >> 16u)) / 4294967295.0;
}

// Sky colour from straight up (zenith) down to the horizon: hazier and paler near the
// horizon, and only by day, so the horizon doesn't glow at night.
// Sky colour from straight up (zenith) down to the horizon. The horizon colour comes
// from the game, so the sky and the terrain's distance fog meet without a seam.
fn sky_gradient(dir: vec3<f32>) -> vec3<f32> {
    // 0 looking straight up, 1 at or below the horizon. The cube keeps the haze
    // thin and hugging the horizon instead of spreading over half the sky.
    let t = pow(1.0 - clamp(dir.y, 0.0, 1.0), 3.0);
    return mix(sky.zenith.xyz, sky.horizon.xyz, t);
}

// Where `dir` lands on a flat plane facing `centre`, as (u, v) measured in units of
// the distance to that plane. Dividing by the cosine of the angle to `centre` is a
// perspective projection, which is what makes a square a true square.
//
// `u` runs along the sun's path (perpendicular to z and to `centre`) and `v` is then
// +z, so shapes follow the arc as it crosses the sky. This only breaks if `centre` is
// exactly +/-z. For directions on the far side of the sky, returns a huge value so
// every "is it inside" test fails.
fn plane_coords(dir: vec3<f32>, centre: vec3<f32>) -> vec2<f32> {
    let d = dot(dir, centre);
    if d <= 0.0 {
        return vec2<f32>(1.0e6);
    }
    let u_axis = normalize(cross(vec3<f32>(0.0, 0.0, 1.0), centre));
    let v_axis = cross(centre, u_axis);
    return vec2<f32>(dot(dir, u_axis), dot(dir, v_axis)) / d;
}

// A texture drawn on a square facing `centre`. Returns its colour and alpha, or zero
// outside the square.
fn textured_disc(
    tex: texture_2d<f32>,
    dir: vec3<f32>,
    centre: vec3<f32>,
    half_size: f32,
) -> vec4<f32> {
    let p = plane_coords(dir, centre);
    if max(abs(p.x), abs(p.y)) >= half_size {
        return vec4<f32>(0.0);
    }
    // Map -half_size..half_size to 0..1. Texture v runs downwards, hence the minus.
    let uv = vec2<f32>(p.x, -p.y) / (2.0 * half_size) + 0.5;
    // textureSampleLevel, not textureSample: the early return above makes this
    // non-uniform control flow, where plain textureSample isn't allowed.
    return textureSampleLevel(tex, sky_sampler, uv, 0.0);
}

// Stars: a few soft round points that turn with the sky and fade in as it gets dark.
fn stars(dir: vec3<f32>) -> f32 {
    let night = 1.0 - smoothstep(0.0, 0.35, sky.sun.w);

    // Rotate so the sun sits at a fixed point. The star field is fixed in this frame,
    // so in the world it turns with the sun. With s = sun.x and c = -sun.y this is a
    // rotation about z by minus the sun's angle. `r` is still a unit vector.
    let s = sky.sun.x;
    let c = -sky.sun.y;
    let r = vec3<f32>(dir.x * c + dir.y * s, -dir.x * s + dir.y * c, dir.z);

    // How big one pixel is, in grid cells. Derivatives have to be taken before any
    // early return that depends on the pixel.
    let pixel = length(fwidth(r)) * STAR_GRID;

    // No stars in daylight, and so no need for the search below. This test uses a
    // uniform, so every pixel takes the same branch.
    if night <= 0.0 {
        return 0.0;
    }

    // Never smaller than a pixel and a bit, so a star always covers a pixel centre.
    let radius = max(STAR_RADIUS, 1.2 * pixel);

    let p = r * STAR_GRID;
    let base = vec3<i32>(floor(p));
    var best = 0.0;

    // A star is a point somewhere in its cell, and covers nearby pixels even when they
    // are in a neighbouring cell, so look at all 27 cells around this one.
    for(var dz = -1; dz <= 1; dz++) {
        for(var dy = -1; dy <= 1; dy++) {
            for(var dx = -1; dx <= 1; dx++) {
                let cell = base + vec3<i32>(dx, dy, dz);
                if hash(cell) < STAR_THRESHOLD {
                    continue;
                }

                // Where in the cell the star sits.
                let jitter = vec3<f32>(
                        hash(cell + vec3<i32>(101, 0, 0)),
                        hash(cell + vec3<i32>(0, 211, 0)),
                        hash(cell + vec3<i32>(0, 0, 307)),
                    );
                let delta = p - (vec3<f32>(cell) + jitter);

                // Split the offset into "towards or away from the sky sphere" and
                // "across it". Only the across part sets the star's shape, so every
                // star is the same size disc whatever its depth.
                let along = dot(delta, r);
                // Only stars close to the sphere count. This makes each one fully on
                // or fully off, and guarantees the 27 cells above contain it.
                if abs(along) > 0.75 {
                    continue;
                }
                let across = length(delta - along * r);

                // Soft edge, one pixel wide.
                let disc = 1.0 - smoothstep(radius - pixel, radius, across);
                let brightness = 0.4 + 0.6 * hash(cell + vec3<i32>(7, 13, 29));
                best = max(best, disc * brightness);
            }
        }
    }
    return best * night;
}
// Warm glow along the horizon on the sun's side when the sun is low.
fn horizon_glow(dir: vec3<f32>) -> vec3<f32> {
    // Peaks when the sun is on the horizon, gone once it's ~25 degrees off it either way.
    let low_sun = 1.0 - smoothstep(0.0, 0.4, abs(sky.sun.y));
    // Strongest looking straight at the sun, falling off all round it.
    let facing = pow(max(dot(dir, sky.sun.xyz), 0.0), 4.0);
    // Hugs the horizon: gone by about 30 degrees up.
    let height = 1.0 - smoothstep(0.0, 0.5, dir.y);
    return vec3<f32>(1.0, 0.35, 0.08) * (0.8 * low_sun * facing * height);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let dir = normalize(in.dir);
    let sun = sky.sun.xyz;

    var colour = sky_gradient(dir);
    let clear = sky.zenith.w;
    colour += horizon_glow(dir) * clear;
    colour += vec3<f32>(stars(dir)) * clear;

    // The sun and moon images are opaque, so they replace the sky where they are,
    // instead of being added to it (which would wash them out against a bright sky).
    // The moon is exactly opposite the sun.
    let sun_pixel = textured_disc(sun_texture, dir, sun, SUN_SIZE);
    colour += sun_pixel.rgb * sun_pixel.a * clear;

    let moon_pixel = textured_disc(moon_texture, dir, -sun, MOON_SIZE);
    colour += moon_pixel.rgb * moon_pixel.a * clear;
    return vec4<f32>(colour, 1.0);
}
