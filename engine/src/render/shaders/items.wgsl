// Items: a block's vertices, shrunk already (mesher::item_mesh), turned about the middle of
// their cell and put where the item is: in the world, or in a hotbar slot with a camera that
// counts in screen pixels. Compiled after block.wgsl, whose fragment shader draws them, so
// they're textured and tinted as the block is.

// Per instance. Must match `Instance` in render/items.rs.
struct Item {
    // Its middle, and how far it's turned about the upright (radians).
    @location(6) place: vec4<f32>,
    @location(7) climate: vec4<f32>,
    // Sky and block light, 0 to 1.
    @location(8) light: vec2<f32>,
    // How far its top is then tipped towards +z (radians), how much it's scaled, and how
    // much of that its width gets.
    @location(9) view: vec3<f32>,
}

@vertex
fn vs_item(in: VertexInput, item: Item) -> VertexOutput {
    let local = vec3<f32>(in.position.xyz) / POSITION_SCALE - POSITION_OFFSET
        + vec3<f32>(0.0, f32(in.position.w) * SECTION_HEIGHT, 0.0) - vec3<f32>(0.5);
    let s = sin(item.place.w);
    let c = cos(item.place.w);
    var turned = vec3<f32>(local.x * c - local.z * s, local.y, local.x * s + local.z * c);
    turned.x *= item.view.z;
    let ts = sin(item.view.x);
    let tc = cos(item.view.x);
    turned = vec3<f32>(turned.x, turned.y * tc - turned.z * ts, turned.y * ts + turned.z * tc);
    turned *= item.view.y;
    let world_position = item.place.xyz + turned;
    var out: VertexOutput;
    out.clip_position = camera.relative_view_proj * vec4<f32>(world_position - camera.eye.xyz, 1.0);
    out.uv = vec2<f32>(in.uv) / UV_SCALE;
    out.layer = in.layers.x;
    out.overlay_layer = in.layers.y;
    out.climate = item.climate;
    out.flags = in.flags;
    out.light = vec4<f32>(item.light, in.light.z, 0.0);
    out.world_position = world_position;
    out.frame_blend = 0.0;
    return out;
}
