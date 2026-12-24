struct Camera {
    view_proj: mat4x4<f32>,
}
@group(0) @binding(0)
var<uniform> camera: Camera;

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    // Positions are already in world space (see outline_vertices).
    var clip = camera.view_proj * vec4<f32>(position, 1.0);
    // The lines lie on the block's own faces, so they're drawn as if a touch nearer, or
    // the two would fight for the same depth. Reverse-Z: nearer is a larger z.
    clip.z *= 1.002;
    return clip;
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0); // black
}
