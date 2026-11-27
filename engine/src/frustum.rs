//! View frustum culling. Pure: no wgpu. Takes a view-projection matrix and answers
//! whether an axis-aligned box could be visible.

use cgmath::{Matrix, Matrix4, Vector4};

/// A plane in the form `normal · p + d = 0`, with the normal unit length and pointing
/// into the visible side, so a point's signed distance is positive when inside.
#[derive(Clone, Copy, Debug)]
struct Plane {
    /// The unit normal, pointing towards the inside of the frustum.
    normal: [f32; 3],
    /// The plane's offset from the origin along the normal.
    d: f32,
}

impl Plane {
    /// Builds a plane from the four coefficients `(a, b, c, d)` of `ax + by + cz + d`,
    /// normalising so distances are in world units.
    ///
    /// * `v`: The coefficients, as a combination of matrix rows.
    fn from_coefficients(v: Vector4<f32>) -> Self {
        let length = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
        Self {
            normal: [v.x / length, v.y / length, v.z / length],
            d: v.w / length,
        }
    }

    /// The signed distance from the plane to a point: positive on the inside.
    ///
    /// * `p`: The point, in world coordinates.
    fn distance(&self, p: [f32; 3]) -> f32 {
        self.normal[0] * p[0] + self.normal[1] * p[1] + self.normal[2] * p[2] + self.d
    }
}

/// The six planes bounding what a camera can see.
pub struct Frustum {
    /// Left, right, bottom, top, near, far; all facing inward.
    planes: [Plane; 6],
}

impl Frustum {
    /// Extracts the frustum from a view-projection matrix.
    ///
    /// * `view_proj`: World space to clip space, in OpenGL conventions (depth from -w
    ///   to w), which is what the camera produces. Do NOT pass the matrix after the
    ///   wgpu depth-range correction: its near plane is different.
    ///
    /// Returns the frustum.
    pub fn from_view_proj(view_proj: Matrix4<f32>) -> Self {
        let (r0, r1, r2, r3) = (
            view_proj.row(0),
            view_proj.row(1),
            view_proj.row(2),
            view_proj.row(3),
        );
        Self {
            // x >= -w, x <= w, then the same for y and z.
            planes: [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r3 + r2, r3 - r2]
                .map(Plane::from_coefficients),
        }
    }

    /// Whether an axis-aligned box might be at least partly inside the frustum.
    ///
    /// For each plane, only the box corner furthest along the plane's normal needs
    /// checking: if it's outside, the whole box is. Conservative: a box near a corner
    /// of the frustum can pass while actually being outside, but a visible box is
    /// never rejected.
    ///
    /// * `min`: The box's minimum corner, in world coordinates.
    /// * `max`: The box's maximum corner.
    ///
    /// Returns `false` only if the box is certainly not visible.
    pub fn intersects_aabb(&self, min: [f32; 3], max: [f32; 3]) -> bool {
        self.planes.iter().all(|plane| {
            let furthest = std::array::from_fn(|i| {
                if plane.normal[i] >= 0.0 {
                    max[i]
                } else {
                    min[i]
                }
            });
            plane.distance(furthest) >= 0.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::{Deg, Point3, Vector3, perspective};

    /// A camera at the origin looking down -z: 90 degrees across, near 0.1, far 100.
    fn frustum() -> Frustum {
        let view = Matrix4::look_at_rh(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, -1.0),
            Vector3::unit_y(),
        );
        Frustum::from_view_proj(perspective(Deg(90.0), 1.0, 0.1, 100.0) * view)
    }

    #[test]
    fn a_box_in_front_is_visible() {
        assert!(frustum().intersects_aabb([-1.0, -1.0, -10.0], [1.0, 1.0, -8.0]));
    }

    #[test]
    fn a_box_behind_the_camera_is_culled() {
        assert!(!frustum().intersects_aabb([-1.0, -1.0, 8.0], [1.0, 1.0, 10.0]));
    }

    #[test]
    fn a_box_far_to_the_side_is_culled() {
        // At z = -10 this fov sees x in -10..10.
        assert!(!frustum().intersects_aabb([-50.0, -1.0, -10.0], [-30.0, 1.0, -8.0]));
        assert!(!frustum().intersects_aabb([30.0, -1.0, -10.0], [50.0, 1.0, -8.0]));
    }

    #[test]
    fn a_box_above_or_below_is_culled() {
        assert!(!frustum().intersects_aabb([-1.0, 30.0, -10.0], [1.0, 50.0, -8.0]));
        assert!(!frustum().intersects_aabb([-1.0, -50.0, -10.0], [1.0, -30.0, -8.0]));
    }

    #[test]
    fn a_box_beyond_the_far_plane_is_culled() {
        assert!(!frustum().intersects_aabb([-1.0, -1.0, -200.0], [1.0, 1.0, -150.0]));
    }

    #[test]
    fn a_box_straddling_an_edge_is_visible() {
        // Half inside the left plane, half outside.
        assert!(frustum().intersects_aabb([-15.0, -1.0, -10.0], [0.0, 1.0, -8.0]));
    }

    #[test]
    fn a_box_containing_the_camera_is_visible() {
        assert!(frustum().intersects_aabb([-8.0, -8.0, -8.0], [8.0, 8.0, 8.0]));
    }
}
