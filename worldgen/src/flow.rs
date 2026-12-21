//! Which way river water flows (TFC's `Flow`): one of sixteen compass directions, or
//! none. Worldgen works it out for each column of a river from the direction of the
//! river's nearest stretch ([`crate::river_carve`]), sampled every four blocks and
//! blended between ([`Flow::lerp4`]), and stores it in the river's water
//! ([`crate::fluid::Fluid::River`]). The engine draws the current from it.
//!
//! Must not depend on anything else in the crate: it's plain geometry.

use serde::{Deserialize, Serialize};

/// A flow direction, in TFC's order: anticlockwise round the unit circle from east,
/// as seen from above with north up (x east, z south), then none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Flow {
    E,
    Ene,
    Ne,
    Nne,
    N,
    Nnw,
    Nw,
    Wnw,
    W,
    Wsw,
    Sw,
    Ssw,
    S,
    Sse,
    Se,
    Ese,
    /// Still: no flow (TFC's `___`).
    None,
}

/// How many directions there are, `None` left out: TFC's `MODULUS`.
const DIRECTIONS: i32 = 16;

impl Flow {
    /// Every flow, in TFC's order, `None` last. The index is `flow as usize`.
    pub const ALL: [Flow; 17] = [
        Flow::E,
        Flow::Ene,
        Flow::Ne,
        Flow::Nne,
        Flow::N,
        Flow::Nnw,
        Flow::Nw,
        Flow::Wnw,
        Flow::W,
        Flow::Wsw,
        Flow::Sw,
        Flow::Ssw,
        Flow::S,
        Flow::Sse,
        Flow::Se,
        Flow::Ese,
        Flow::None,
    ];

    /// The flow at an index in [`Flow::ALL`], or `None` past the end (TFC's `valueOf`).
    ///
    /// * `index`: The index.
    pub fn from_index(index: i32) -> Flow {
        usize::try_from(index)
            .ok()
            .and_then(|i| Flow::ALL.get(i))
            .copied()
            .unwrap_or(Flow::None)
    }

    /// The direction nearest an angle (TFC's `fromAngle`).
    ///
    /// * `angle`: Radians anticlockwise from east, -π to π, with north at π/2: the angle
    ///   of `(x, -z)`.
    pub fn from_angle(angle: f64) -> Flow {
        // Java's `Math.round`, which rounds halves up (Rust's `round` takes them away
        // from zero, so -0.5 would land on the other side of east).
        let mut index = (8.0 * (angle / std::f64::consts::PI) + 0.5).floor() as i32;
        if index < 0 {
            index += DIRECTIONS;
        }
        Flow::ALL[index as usize]
    }

    /// A unit vector along the flow, `[x, z]`, or `[0, 0]` for none (TFC's `getVector`,
    /// without its y).
    pub fn vector(self) -> [f32; 2] {
        if self == Flow::None {
            return [0.0, 0.0];
        }
        let angle = self as usize as f32 / 8.0 * std::f32::consts::PI;
        [angle.cos(), -angle.sin()]
    }

    /// Blends the flows at the four corners of a square (TFC's four-way `lerp`): along x
    /// on each edge, then along z between them, leaning towards a flow over none.
    ///
    /// * `flow00`, `flow01`: The corners at the low z: low x, then high x.
    /// * `flow10`, `flow11`: The corners at the high z: low x, then high x.
    /// * `delta0`: How far along x, 0 to 1.
    /// * `delta1`: How far along z, 0 to 1.
    pub fn lerp4(
        flow00: Flow,
        flow01: Flow,
        flow10: Flow,
        flow11: Flow,
        delta0: f32,
        delta1: f32,
    ) -> Flow {
        let flow0 = Flow::lerp(flow00, flow01, delta0);
        let flow1 = Flow::lerp(flow10, flow11, delta0);
        Flow::lerp_weighted(
            flow0,
            flow1,
            delta1,
            lerp_weight(flow00, flow01, delta0),
            lerp_weight(flow10, flow11, delta0),
        )
    }

    /// Blends two flows (TFC's two-way `lerp`), leaning towards a flow over none.
    ///
    /// * `left`, `right`: The flows at 0 and 1.
    /// * `delta`: How far from `left` to `right`, 0 to 1.
    pub fn lerp(left: Flow, right: Flow, delta: f32) -> Flow {
        let weight = |flow: Flow| if flow == Flow::None { 0.0 } else { 1.0 };
        Flow::lerp_weighted(left, right, delta, weight(left), weight(right))
    }

    /// Blends two flows, each with a weight: how much of it is a real flow, not none
    /// (TFC's private `lerp`).
    fn lerp_weighted(
        left: Flow,
        right: Flow,
        delta: f32,
        weight_left: f32,
        weight_right: f32,
    ) -> Flow {
        let weight = || lerp_f32(delta, weight_left, weight_right);
        match (left, right) {
            (Flow::None, Flow::None) => Flow::None,
            (Flow::None, _) => {
                if weight() < 0.5 {
                    left
                } else {
                    right
                }
            }
            (_, Flow::None) => {
                if weight() >= 0.5 {
                    left
                } else {
                    right
                }
            }
            _ => Flow::lerp_directions(left, right, delta),
        }
    }

    /// Blends two real flows (TFC's `lerpNonEmpty`): by the shorter way round the
    /// circle; opposite ones give none at exactly halfway, else the nearer one.
    fn lerp_directions(left: Flow, right: Flow, delta: f32) -> Flow {
        let (l, r) = (left as i32, right as i32);
        let apart = (l - r).abs();
        if apart == 8 {
            if delta == 0.5 {
                Flow::None
            } else if delta < 0.5 {
                left
            } else {
                right
            }
        } else if apart < 8 {
            Flow::ALL[lerp_index(l, r, delta) as usize]
        } else {
            // The short way crosses east: lift the smaller past it, then wrap.
            let (l, r) = if l < r {
                (l + DIRECTIONS, r)
            } else {
                (l, r + DIRECTIONS)
            };
            Flow::ALL[(lerp_index(l, r, delta) % DIRECTIONS) as usize]
        }
    }
}

/// Minecraft's `Mth.lerp`: `a` at 0 to `b` at 1.
fn lerp_f32(delta: f32, a: f32, b: f32) -> f32 {
    a + delta * (b - a)
}

/// Two indices blended and rounded (TFC's integer `lerp`: Java's `Math.round`, which
/// rounds halves up).
fn lerp_index(left: i32, right: i32, delta: f32) -> i32 {
    (lerp_f32(delta, left as f32, right as f32) + 0.5).floor() as i32
}

/// How much of a blend of two flows is a real flow, not none (TFC's `lerpWeight`).
fn lerp_weight(left: Flow, right: Flow, delta: f32) -> f32 {
    match (left, right) {
        (Flow::None, Flow::None) => 0.0,
        (Flow::None, _) => delta,
        (_, Flow::None) => 1.0 - delta,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn a_flow_is_one_byte() {
        assert_eq!(std::mem::size_of::<Flow>(), 1);
    }

    #[test]
    fn angles_snap_to_the_nearest_of_sixteen_directions() {
        assert_eq!(Flow::from_angle(0.0), Flow::E);
        assert_eq!(Flow::from_angle(PI / 2.0), Flow::N);
        assert_eq!(Flow::from_angle(PI), Flow::W);
        assert_eq!(Flow::from_angle(-PI), Flow::W);
        assert_eq!(Flow::from_angle(-PI / 2.0), Flow::S);
        assert_eq!(Flow::from_angle(-PI / 8.0), Flow::Ese);
        assert_eq!(Flow::from_angle(PI / 8.0 + 0.01), Flow::Ene);
        // Halfway between east and east-south-east: Java rounds up, to east.
        assert_eq!(Flow::from_angle(-PI / 16.0), Flow::E);
    }

    #[test]
    fn vectors_point_the_way_they_say() {
        let close =
            |[x, z]: [f32; 2], [ex, ez]: [f32; 2]| (x - ex).abs() < 1e-6 && (z - ez).abs() < 1e-6;
        assert!(close(Flow::E.vector(), [1.0, 0.0]));
        // North is -z.
        assert!(close(Flow::N.vector(), [0.0, -1.0]));
        assert!(close(Flow::S.vector(), [0.0, 1.0]));
        assert!(close(Flow::W.vector(), [-1.0, 0.0]));
        assert_eq!(Flow::None.vector(), [0.0, 0.0]);
        for flow in &Flow::ALL[..16] {
            let [x, z] = flow.vector();
            assert!((x * x + z * z - 1.0).abs() < 1e-5);
            // The angle of (x, -z) gives the flow back.
            assert_eq!(Flow::from_angle((-z as f64).atan2(x as f64)), *flow);
        }
    }

    #[test]
    fn blending_two_flows_goes_the_short_way_round() {
        assert_eq!(Flow::lerp(Flow::E, Flow::N, 0.5), Flow::Ne);
        assert_eq!(Flow::lerp(Flow::E, Flow::N, 0.0), Flow::E);
        assert_eq!(Flow::lerp(Flow::E, Flow::N, 1.0), Flow::N);
        // East to south-east the short way crosses east: not through west.
        assert_eq!(Flow::lerp(Flow::Ene, Flow::Se, 0.5), Flow::E);
        assert_eq!(Flow::lerp(Flow::Se, Flow::Ene, 0.5), Flow::E);
        // Opposites: none at exactly halfway, else the nearer.
        assert_eq!(Flow::lerp(Flow::E, Flow::W, 0.5), Flow::None);
        assert_eq!(Flow::lerp(Flow::E, Flow::W, 0.4), Flow::E);
        assert_eq!(Flow::lerp(Flow::E, Flow::W, 0.6), Flow::W);
    }

    #[test]
    fn a_flow_wins_over_none_at_halfway() {
        assert_eq!(Flow::lerp(Flow::None, Flow::N, 0.5), Flow::N);
        assert_eq!(Flow::lerp(Flow::N, Flow::None, 0.5), Flow::N);
        assert_eq!(Flow::lerp(Flow::None, Flow::N, 0.4), Flow::None);
        assert_eq!(Flow::lerp(Flow::N, Flow::None, 0.6), Flow::None);
        assert_eq!(Flow::lerp(Flow::None, Flow::None, 0.5), Flow::None);
    }

    #[test]
    fn a_square_blends_along_x_then_z() {
        let f = |dx, dz| Flow::lerp4(Flow::E, Flow::E, Flow::N, Flow::N, dx, dz);
        assert_eq!(f(0.0, 0.0), Flow::E);
        assert_eq!(f(0.7, 0.5), Flow::Ne);
        assert_eq!(f(0.2, 1.0), Flow::N);
        // A river's edge: one corner flows, three don't. The flow only reaches near it.
        let edge = |dx, dz| Flow::lerp4(Flow::S, Flow::None, Flow::None, Flow::None, dx, dz);
        assert_eq!(edge(0.0, 0.0), Flow::S);
        assert_eq!(edge(0.75, 0.75), Flow::None);
    }

    #[test]
    fn indices_out_of_range_are_none() {
        assert_eq!(Flow::from_index(0), Flow::E);
        assert_eq!(Flow::from_index(16), Flow::None);
        assert_eq!(Flow::from_index(-1), Flow::None);
        assert_eq!(Flow::from_index(99), Flow::None);
    }
}
