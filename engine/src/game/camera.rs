use cgmath::{Matrix4, Point3, Vector3};

#[derive(Clone, Copy)]
pub struct Camera {
    pub position: Point3<f32>,
    pub yaw: f32,
    pub pitch: f32,
    pub fovy: f32,
    pub znear: f32,
    pub zfar: f32,
}

impl Camera {
    pub fn new(position: Point3<f32>) -> Self {
        Self {
            position,
            yaw: 0.0,
            pitch: 0.0,
            fovy: 70.0,
            znear: 0.2,
            zfar: 1000.0,
        }
    }

    pub fn forward(&self) -> Vector3<f32> {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vector3::new(cp * sy, sp, -cp * cy)
    }

    pub fn view_proj(&self, aspect: f32) -> Matrix4<f32> {
        let view = Matrix4::look_to_rh(self.position, self.forward(), Vector3::unit_y());
        let proj = cgmath::perspective(cgmath::Deg(self.fovy), aspect, self.znear, self.zfar);
        proj * view
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cgmath::{InnerSpace, Vector4}; // InnerSpace for .magnitude()
    use std::f32::consts::FRAC_PI_2;

    fn camera(yaw: f32, pitch: f32) -> Camera {
        let mut c = Camera::new(Point3::new(0.0, 0.0, 0.0));
        c.yaw = yaw;
        c.pitch = pitch;
        c
    }

    fn assert_close(a: Vector3<f32>, b: Vector3<f32>) {
        assert!((a - b).magnitude() < 1e-5, "{a:?} != {b:?}");
    }

    /// Where `p` lands in clip space.
    fn clip(c: &Camera, aspect: f32, p: Point3<f32>) -> Vector4<f32> {
        c.view_proj(aspect) * p.to_homogeneous()
    }

    /// Normalised device coordinates: x, y in -1..1 across the screen, z is depth.
    fn ndc(c: &Camera, aspect: f32, p: Point3<f32>) -> Vector3<f32> {
        let v = clip(c, aspect, p);
        v.truncate() / v.w
    }

    // forward()

    #[test]
    fn the_default_camera_looks_down_negative_z() {
        // The same direction W moves.
        assert_eq!(camera(0.0, 0.0).forward(), Vector3::new(0.0, 0.0, -1.0));
    }

    #[test]
    fn positive_yaw_turns_right_towards_positive_x() {
        // Right-handed, looking down -Z: the right of the screen is +X.
        assert_close(camera(FRAC_PI_2, 0.0).forward(), Vector3::unit_x());
    }

    #[test]
    fn positive_pitch_looks_up() {
        assert_close(camera(0.0, FRAC_PI_2).forward(), Vector3::unit_y());
    }

    #[test]
    fn forward_is_always_a_unit_vector() {
        for yaw in [-3.0, -1.0, 0.0, 0.7, 2.5] {
            for pitch in [-1.5, -0.4, 0.0, 0.9, 1.5] {
                let len = camera(yaw, pitch).forward().magnitude();
                assert!((len - 1.0).abs() < 1e-5, "yaw {yaw} pitch {pitch}: {len}");
            }
        }
    }

    // view_proj()

    #[test]
    fn a_point_straight_ahead_lands_in_the_middle_of_the_screen() {
        let p = ndc(&camera(0.0, 0.0), 1.0, Point3::new(0.0, 0.0, -10.0));
        assert!(p.x.abs() < 1e-6 && p.y.abs() < 1e-6, "{p:?}");
    }

    #[test]
    fn screen_axes_point_right_and_up() {
        let c = camera(0.0, 0.0);
        assert!(
            ndc(&c, 1.0, Point3::new(1.0, 0.0, -10.0)).x > 0.0,
            "+X is right"
        );
        assert!(
            ndc(&c, 1.0, Point3::new(0.0, 1.0, -10.0)).y > 0.0,
            "+Y is up"
        );
    }

    #[test]
    fn points_behind_the_camera_have_negative_w() {
        // The GPU clips w < 0, which is what stops things behind you being drawn mirrored.
        assert!(clip(&camera(0.0, 0.0), 1.0, Point3::new(0.0, 0.0, 10.0)).w < 0.0);
    }

    #[test]
    fn view_follows_the_camera_position_and_yaw() {
        let mut c = camera(FRAC_PI_2, 0.0); // looking along +X
        c.position = Point3::new(5.0, 70.0, -3.0);
        let p = ndc(&c, 1.0, Point3::new(15.0, 70.0, -3.0));
        assert!(p.x.abs() < 1e-5 && p.y.abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn a_wider_window_squeezes_x_but_not_y() {
        let c = camera(0.0, 0.0);
        let p = Point3::new(1.0, 1.0, -10.0);
        let (square, wide) = (ndc(&c, 1.0, p), ndc(&c, 2.0, p));
        assert!(
            (wide.x - square.x / 2.0).abs() < 1e-6,
            "{square:?} vs {wide:?}"
        );
        assert!((wide.y - square.y).abs() < 1e-6, "{square:?} vs {wide:?}");
    }
}
