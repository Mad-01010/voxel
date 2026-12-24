// Particles: a square facing the camera for each. This file is compiled after block.wgsl
// (see particles.rs), so it uses that file's camera, block textures, light and climate
// colours: a falling leaf is coloured by the very code its tree is.

// Group 1 is the chunk's origin for block.wgsl's entry points; these two never use it, so
// the slot is free for them.
@group(1) @binding(0)
var particle_textures: texture_2d_array<f32>;

// One particle (Instance in particles.rs).
struct Particle {
    // xyz = its middle, w = how wide it is.
    @location(0) place: vec4<f32>,
    // Its picture: the top-left corner, then the size, in texture coordinates.
    @location(1) picture: vec4<f32>,
    // Linear RGB and how solid it is.
    @location(2) colour: vec4<f32>,
    // Packed as a block vertex's.
    @location(3) climate: vec4<f32>,
    @location(4) layer: u32,
    // The block shader's tint flags.
    @location(5) tint: u32,
    // x = sky light, y = block light (0 to 1), z = 1 if its picture is a block texture.
    @location(6) light: vec4<f32>,
    // How far it's turned, in radians.
    @location(7) roll: f32,
    // Where its tint is worked out: where it came from.
    @location(8) tint_at: vec3<f32>,
}

struct ParticleOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @interpolate(flat)
    @location(1) colour: vec4<f32>,
    @interpolate(flat)
    @location(2) climate: vec4<f32>,
    @interpolate(flat)
    @location(3) layer: u32,
    @interpolate(flat)
    @location(4) tint: u32,
    @interpolate(flat)
    @location(5) light: vec4<f32>,
    @interpolate(flat)
    @location(6) centre: vec3<f32>,
    @interpolate(flat)
    @location(7) tint_at: vec3<f32>,
}

@vertex
fn vs_particle(@builtin(vertex_index) i: u32, particle: Particle) -> ParticleOutput {
    var corners = array<vec2<f32>, 6>(
            vec2<f32>(0.0, 0.0),
            vec2<f32>(1.0, 0.0),
            vec2<f32>(0.0, 1.0),
            vec2<f32>(0.0, 1.0),
            vec2<f32>(1.0, 0.0),
            vec2<f32>(1.0, 1.0),
        );
    let corner = corners[i];

    // A "billboard": build a square square-on to the line to the camera. `right` and `up`
    // are its two edges' directions.
    let centre = particle.place.xyz - camera.eye.xyz;
    let forward = normalize(-centre);
    var right = cross(vec3<f32>(0.0, 1.0, 0.0), forward);
    // Looking straight down or up at it, any sideways will do.
    if dot(right, right) < 0.0001 {
        right = vec3<f32>(1.0, 0.0, 0.0);
    }
    right = normalize(right);
    let up = cross(forward, right);

    // Turn the corner round the middle before stretching the square into the world.
    let c = cos(particle.roll);
    let s = sin(particle.roll);
    let from_middle = corner - 0.5;
    let turned = vec2<f32>(from_middle.x * c - from_middle.y * s, from_middle.x * s + from_middle.y * c)
        * particle.place.w;
    let position = centre + right * turned.x + up * turned.y;

    var out: ParticleOutput;
    out.clip_position = camera.relative_view_proj * vec4<f32>(position, 1.0);
    // v runs down the texture, so the bottom corners take the picture's bottom.
    out.uv = particle.picture.xy + vec2<f32>(corner.x, 1.0 - corner.y) * particle.picture.zw;
    out.colour = particle.colour;
    out.climate = vec4<f32>(
            mix(TEMPERATURE_MIN, TEMPERATURE_MAX, particle.climate.x),
            particle.climate.y * MAX_RAINFALL,
            particle.climate.z * 2.0 - 1.0,
            particle.climate.w * MAX_RAINFALL,
        );
    out.layer = particle.layer;
    out.tint = particle.tint;
    out.light = particle.light;
    out.centre = particle.place.xyz;
    out.tint_at = particle.tint_at;
    return out;
}

@fragment
fn fs_particle(in: ParticleOutput) -> @location(0) vec4<f32> {
    // Both are sampled (textureSample can't sit inside an `if` that differs by pixel).
    let own = textureSample(particle_textures, block_sampler, in.uv, in.layer);
    let of_block = textureSample(block_textures, block_sampler, in.uv, in.layer);
    let pixel = select(own, of_block, in.light.z > 0.0);

    var tint = vec3<f32>(1.0);
    if (in.tint & FLAG_SPRING) != 0u {
        tint = SPRING_TINT;
    } else if ((in.tint >> FLAG_WATER_SHIFT) & 3u) == WATER_STILL {
        tint = climate_colour(
                MAP_WATER,
                temperature_now(in.climate.x, SEA_LEVEL, in.tint_at.z),
                groundwater_now(in.climate),
            );
    } else if (in.tint & FLAG_TINT_BASE) != 0u {
        tint = tint_colour(
                (in.tint >> FLAG_COLOUR_SHIFT) & 3u,
                (in.tint >> FLAG_AUTUMN_SHIFT) & 255u,
                in.climate,
                in.tint_at,
                vec3<i32>(floor(in.tint_at)),
            );
    }

    let alpha = pixel.a * in.colour.a;
    if alpha < 0.02 {
        discard;
    }
    let sky = light_brightness(in.light.x) * camera.sky.x;
    let light = mix(AMBIENT, 1.0, max(sky, light_brightness(in.light.y)));
    let colour = pixel.rgb * in.colour.rgb * tint * light;
    let fog = clamp(
            (distance(in.centre, camera.eye.xyz) - camera.sky.y) / (camera.sky.z - camera.sky.y),
            0.0,
            1.0,
        );
    return vec4<f32>(mix(colour, camera.fog_colour.xyz, fog), alpha);
}
