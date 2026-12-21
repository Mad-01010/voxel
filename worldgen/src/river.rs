//! River networks: trees of straight segments grown inland from the coast.
//!
//! Positions here are continuous (`f64`) grid coordinates, not grid points. A river is a set of
//! [`Edge`]s, each pointing `source -> drain` (upstream -> downstream). They're built from the
//! mouth upwards: first a trunk, then branches off the trunk, then branches off those.
//!
//! **Yours:** the geometry ([`orientation`], [`on_segment`], [`segments_intersect`],
//! [`project_along`], [`distance_to_segment_sq`]) and one growth step ([`compute_next`]).
//!
//! **Provided:** [`RiverBuilder`] (one river) and [`build_all`] (all rivers in a region, growing
//! in turns so they share the land). Read them once your pieces pass their tests: every rule
//! from the explanation is in there, commented.
//!
//! From TFC's `River` and `RiverHelpers`.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};

use crate::rng::Rng;

/// Branches must leave at least this many radians away from the edge they split off.
pub const MIN_BRANCH_ANGLE: f64 = 0.4;
/// Branches can't start closer than this many steps to the mouth.
pub const MIN_BRANCH_DISTANCE: u32 = 2;
/// Rivers with fewer edges than this are discarded.
pub const MIN_RIVER_EDGE_COUNT: usize = 6;

/// A point on a river.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    /// Unique within a region's rivers. Use it to ask "is this the *same* vertex?": two
    /// different vertices could, in principle, have equal coordinates.
    pub id: u32,
    pub x: f64,
    pub z: f64,
    /// The direction the river was heading (going upstream) when it reached here, in radians.
    pub angle: f64,
    /// The length of the step that reached here.
    pub length: f64,
    /// Steps from the mouth (the mouth itself is 0).
    pub distance: u32,
}

impl Vertex {
    pub fn pos(&self) -> (f64, f64) {
        (self.x, self.z)
    }
}

/// A river segment, from `source` (upstream) to `drain` (downstream).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    pub source: Vertex,
    pub drain: Vertex,
}

// ---------------------------------------------------------------------------------------------
// Geometry (yours)
// ---------------------------------------------------------------------------------------------

/// Which way you turn going `p -> q -> r`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Collinear,
    Clockwise,
    Anticlockwise,
}

/// The orientation of three points, from the sign of
/// `(q.z - p.z) * (r.x - q.x) - (q.x - p.x) * (r.z - q.z)`:
/// exactly 0 is `Collinear`, positive `Clockwise`, negative `Anticlockwise`.
///
/// (That expression is a 2D cross product: the signed area of the parallelogram the two
/// steps span. Its sign says which side of the line `p -> q` the point `r` is on.)
pub fn orientation(p: (f64, f64), q: (f64, f64), r: (f64, f64)) -> Orientation {
    let cross = (q.1 - p.1) * (r.0 - q.0) - (q.0 - p.0) * (r.1 - q.1);

    match cross.partial_cmp(&0.0) {
        Some(Ordering::Equal) => Orientation::Collinear,
        Some(Ordering::Greater) => Orientation::Clockwise,
        Some(Ordering::Less) | None => Orientation::Anticlockwise,
    }
}

/// Given three collinear points, is `q` within the segment `p -> r`? That is: is `q` inside the
/// axis-aligned bounding box of `p` and `r` (inclusive)?
pub fn on_segment(p: (f64, f64), q: (f64, f64), r: (f64, f64)) -> bool {
    q.0 >= p.0.min(r.0) && q.0 <= p.0.max(r.0) && q.1 >= p.1.min(r.1) && q.1 <= p.1.max(r.1)
}

/// Do segments `p1 -> q1` and `p2 -> q2` touch or cross?
///
/// The classic test. Let `o1..o4` be:
/// `o1 = orientation(p1, q1, p2)`, `o2 = orientation(p1, q1, q2)`,
/// `o3 = orientation(p2, q2, p1)`, `o4 = orientation(p2, q2, q1)`.
///
/// - **General case:** they cross if `o1 != o2` (the ends of segment 2 are on different sides of
///   line 1) *and* `o3 != o4` (the ends of segment 1 are on different sides of line 2).
/// - **Special cases:** if any `o` is `Collinear`, that endpoint lies on the other segment's line;
///   they touch if it's also `on_segment`:
///   `o1` collinear and `on_segment(p1, p2, q1)`, `o2` and `on_segment(p1, q2, q1)`,
///   `o3` and `on_segment(p2, p1, q2)`, `o4` and `on_segment(p2, q1, q2)`.
pub fn segments_intersect(p1: (f64, f64), q1: (f64, f64), p2: (f64, f64), q2: (f64, f64)) -> bool {
    let o1 = orientation(p1, q1, p2);
    let o2 = orientation(p1, q1, q2);
    let o3 = orientation(p2, q2, p1);
    let o4 = orientation(p2, q2, q1);
    (o1 != o2 && o3 != o4)
        || (o1 == Orientation::Collinear && on_segment(p1, p2, q1))
        || (o2 == Orientation::Collinear && on_segment(p1, q2, q1))
        || (o3 == Orientation::Collinear && on_segment(p2, p1, q2))
        || (o4 == Orientation::Collinear && on_segment(p2, q1, q2))
}

/// How far along segment `v -> w` the point `p` projects, clamped to `0..=1` (0 = at `v`,
/// 1 = at `w`). If the segment has zero length, 0.
///
/// `t = ((p - v) . (w - v)) / |w - v|^2`, then clamp. (The dot product measures how much of
/// `p - v` points along the segment; dividing by the squared length scales that to 0..1.)
pub fn project_along(v: (f64, f64), w: (f64, f64), p: (f64, f64)) -> f64 {
    let dx = w.0 - v.0;
    let dz = w.1 - v.1;
    let len_sq = dx.powi(2) + dz.powi(2);
    if len_sq == 0.0 {
        return 0.0;
    }
    let dot = (p.0 - v.0) * dx + (p.1 - v.1) * dz;
    (dot / len_sq).clamp(0.0, 1.0)
}

/// Squared distance from `p` to the nearest point on segment `v -> w`: find `t` with
/// [`project_along`], the nearest point is `v + t * (w - v)`, and return the squared distance to
/// it. (Squared, to skip the `sqrt`; compare it against squared thresholds.)
pub fn distance_to_segment_sq(v: (f64, f64), w: (f64, f64), p: (f64, f64)) -> f64 {
    let t = project_along(v, w, p);
    let (near_x, near_z) = (v.0 + t * (w.0 - v.0), v.1 + t * (w.1 - v.1));
    let (dx, dz) = (p.0 - near_x, p.1 - near_z);
    dx.powi(2) + dz.powi(2)
}

// ---------------------------------------------------------------------------------------------
// One growth step (yours)
// ---------------------------------------------------------------------------------------------

/// The next vertex upstream of `prev`, with the given new `id`.
///
/// - **Angle:** if `distance == 0` (stepping off the mouth), keep `prev.angle` exactly, with no
///   rolls. Otherwise turn by `rng.next_f64() * 0.5 + 0.2` radians (0.2 to 0.7), left or right
///   by `rng.next_bool()` (true = add, false = subtract). Roll the amount first, then the side.
/// - **Length:** `length * (rng.next_f64() * 0.08 + 0.92)`: each step is up to 8% shorter, so
///   rivers get finer towards their sources. Roll this last.
/// - **Position:** `prev + (cos(angle), sin(angle)) * new length`.
/// - **Distance:** `distance + 1`.
///
/// Note `length` and `distance` are parameters rather than taken from `prev`: a branch passes a
/// slightly larger `distance` than its branch point has, so its turns start wandering at once.
pub fn compute_next(rng: &mut Rng, prev: &Vertex, length: f64, distance: u32, id: u32) -> Vertex {
    let mut angle = prev.angle;
    if distance != 0 {
        let delta = rng.next_f64() * 0.5 + 0.2;
        if rng.next_bool() {
            angle += delta;
        } else {
            angle -= delta;
        }
    }
    let new_length = length * (rng.next_f64() * 0.08 + 0.92);
    let (x, z) = (
        prev.x + angle.cos() * new_length,
        prev.z + angle.sin() * new_length,
    );
    Vertex {
        id,
        x,
        z,
        angle,
        length: new_length,
        distance: distance + 1,
    }
}

// ---------------------------------------------------------------------------------------------
// Building rivers (provided)
// ---------------------------------------------------------------------------------------------

/// "Is this step allowed by the terrain?", from `prev` (downstream) to `next` (upstream).
/// The region supplies this.
pub type LegalStep<'a> = &'a dyn Fn(&Vertex, &Vertex) -> bool;

/// One river under construction.
pub struct RiverBuilder {
    /// Position in the list of builders; used to make vertex ids unique per river.
    index: u32,
    next_local_id: u32,
    rng: Rng,
    pub edges: Vec<Edge>,
    /// Edges whose drain vertex we may still branch from.
    branch_queue: VecDeque<Edge>,
    root: Vertex,
    /// Target number of steps from the mouth for the trunk and branches.
    depth: u32,
    /// Rivers must stay this far apart, squared.
    feather_sq: f64,
}

impl RiverBuilder {
    /// A river with its mouth at `(x, z)`, heading `angle` inland.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is an independent setting of one river; only two callers"
    )]
    pub fn new(
        index: u32,
        rng: Rng,
        x: f64,
        z: f64,
        angle: f64,
        length: f64,
        depth: u32,
        feather: f64,
    ) -> Self {
        let mut builder = Self {
            index,
            next_local_id: 0,
            rng,
            edges: Vec::new(),
            branch_queue: VecDeque::new(),
            root: Vertex {
                id: 0,
                x,
                z,
                angle,
                length,
                distance: 0,
            },
            depth,
            feather_sq: feather * feather,
        };
        builder.root.id = builder.new_id();
        builder
    }

    /// The river's mouth.
    pub fn mouth(&self) -> Vertex {
        self.root
    }

    /// Ids are `river index` in the high 16 bits and a counter in the low 16, so they're unique
    /// across all rivers without the builders having to share a counter.
    fn new_id(&mut self) -> u32 {
        let id = (self.index << 16) | self.next_local_id;
        self.next_local_id += 1;
        id
    }

    fn step(&mut self, prev: &Vertex, distance: u32) -> Vertex {
        let id = self.new_id();
        compute_next(&mut self.rng, prev, prev.length, distance, id)
    }

    /// Would `edge` cross, or come too close to, one of this river's own edges? Edges that share
    /// the new edge's drain vertex are skipped: that's the point it's attached at.
    pub fn conflicts_with(&self, edge: &Edge) -> bool {
        self.edges.iter().any(|e| {
            e.source.id != edge.drain.id
                && e.drain.id != edge.drain.id
                && (distance_to_segment_sq(e.source.pos(), e.drain.pos(), edge.source.pos())
                    < self.feather_sq
                    || segments_intersect(
                        e.source.pos(),
                        e.drain.pos(),
                        edge.source.pos(),
                        edge.drain.pos(),
                    ))
        })
    }

    /// Is `edge` blocked: by the terrain, by this river, or by any other river?
    fn blocked(&self, edge: &Edge, others: &[Option<RiverBuilder>], legal: LegalStep) -> bool {
        !legal(&edge.drain, &edge.source)
            || self.conflicts_with(edge)
            || others
                .iter()
                .flatten()
                .any(|other| other.conflicts_with(edge))
    }

    /// Grows the trunk. Returns `true` if the river should go on to grow branches.
    ///
    /// TFC quirk, kept: only a trunk that was *blocked* goes on to branch. One that runs its
    /// full length unblocked returns `false` and stays a single line. It's rare, since trunks
    /// almost always hit the coast's shape or another river first.
    pub fn build_trunk(&mut self, others: &[Option<RiverBuilder>], legal: LegalStep) -> bool {
        let mut prev = self.root;
        let length = self.depth + self.rng.below(1 + (self.depth as f32 * 0.3) as u32);
        for _ in 0..length {
            let next = self.step(&prev, prev.distance);
            let edge = Edge {
                source: next,
                drain: prev,
            };
            if self.blocked(&edge, others, legal) {
                self.prune_if_too_short();
                return true;
            }
            self.edges.push(edge);
            prev = next;
            if prev.distance < self.depth && prev.distance >= MIN_BRANCH_DISTANCE {
                self.branch_queue.push_back(edge);
            }
        }
        false
    }

    /// Tries one branch from the next queued branch point. Returns `true` once there's nothing
    /// left to branch from (the river is finished).
    pub fn build_branch(&mut self, others: &[Option<RiverBuilder>], legal: LegalStep) -> bool {
        let Some(from) = self.branch_queue.pop_front() else {
            self.prune_if_too_short();
            return true;
        };

        // Branch off the queued edge's drain end. Its distance gets a random 0..=2 extra, so
        // the branch wanders from its first step.
        let start = from.drain;
        let mut distance = start.distance + self.rng.below(3);
        let first = self.step(&start, distance);

        // Don't leave in nearly the same direction as the edge we're branching off.
        let delta = (from.source.angle - first.angle).abs();
        if delta < MIN_BRANCH_ANGLE || std::f64::consts::TAU - delta < MIN_BRANCH_ANGLE {
            return false;
        }

        let first_edge = Edge {
            source: first,
            drain: start,
        };
        if self.blocked(&first_edge, others, legal) {
            return false;
        }
        // Collect the branch separately and commit it at the end. (Edges of an uncommitted
        // branch aren't checked against each other; TFC does the same.)
        let mut branch = vec![first_edge];
        let mut prev = first;
        let budget = (self.depth as i64 - prev.distance as i64
            + self.rng.below(1 + (self.depth as f32 * 0.3) as u32) as i64)
            .max(0);
        for _ in 0..budget {
            let next = self.step(&prev, distance);
            let edge = Edge {
                source: next,
                drain: prev,
            };
            if self.blocked(&edge, others, legal) {
                break;
            }
            branch.push(edge);
            prev = next;
            distance = next.distance;
            if distance < self.depth && distance >= MIN_BRANCH_DISTANCE {
                self.branch_queue.push_back(edge);
            }
        }
        self.edges.extend(branch);
        false
    }

    fn prune_if_too_short(&mut self) {
        if self.edges.len() < MIN_RIVER_EDGE_COUNT {
            self.edges.clear();
            self.branch_queue.clear();
        }
    }

    /// Priority: bigger rivers (and ones with more places left to branch) grow first.
    fn priority(&self) -> usize {
        self.edges.len() + 10 * self.branch_queue.len()
    }
}

/// Grows every river, in turns, and returns all their edges.
///
/// 1. Every builder grows its trunk. The ones that should branch go into a max-heap keyed by
///    [`RiverBuilder::priority`].
/// 2. Repeatedly: pop the biggest river, grow one branch, push it back unless it's finished.
///
/// **The borrow trick.** Growing a river needs `&mut` to that builder *and* `&` to all the others
/// (to check for collisions). Rust won't let you hold both into the same `Vec`, so the builders
/// live in a `Vec<Option<RiverBuilder>>`: the one being grown is `take()`n out (leaving `None`),
/// grown against the rest, and put back.
pub fn build_all(builders: Vec<RiverBuilder>, legal: LegalStep) -> Vec<RiverBuilder> {
    let mut slots: Vec<Option<RiverBuilder>> = builders.into_iter().map(Some).collect();
    // (priority, Reverse(index)): ties go to the river that was added first.
    let mut heap: BinaryHeap<(usize, std::cmp::Reverse<usize>)> = BinaryHeap::new();

    for i in 0..slots.len() {
        let mut builder = slots[i].take().unwrap();
        let branches = builder.build_trunk(&slots, legal);
        let priority = builder.priority();
        slots[i] = Some(builder);
        if branches {
            heap.push((priority, std::cmp::Reverse(i)));
        }
    }

    while let Some((_, std::cmp::Reverse(i))) = heap.pop() {
        let mut builder = slots[i].take().unwrap();
        let finished = builder.build_branch(&slots, legal);
        let priority = builder.priority();
        slots[i] = Some(builder);
        if !finished {
            heap.push((priority, std::cmp::Reverse(i)));
        }
    }

    slots.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn orientation_cases() {
        assert_eq!(
            orientation((0.0, 0.0), (1.0, 0.0), (2.0, 0.0)),
            Orientation::Collinear
        );
        let left = orientation((0.0, 0.0), (1.0, 0.0), (1.0, 1.0));
        let right = orientation((0.0, 0.0), (1.0, 0.0), (1.0, -1.0));
        assert_ne!(left, Orientation::Collinear);
        assert_ne!(right, Orientation::Collinear);
        assert_ne!(left, right, "turning the other way flips the orientation");
        assert_eq!(
            orientation((0.0, 0.0), (1.0, 0.0), (1.0, -1.0)),
            Orientation::Clockwise
        );
    }

    #[test]
    fn on_segment_cases() {
        assert!(on_segment((0.0, 0.0), (1.0, 1.0), (2.0, 2.0)));
        assert!(
            on_segment((0.0, 0.0), (2.0, 2.0), (2.0, 2.0)),
            "endpoints count"
        );
        assert!(!on_segment((0.0, 0.0), (3.0, 3.0), (2.0, 2.0)));
        assert!(
            on_segment((2.0, 2.0), (1.0, 1.0), (0.0, 0.0)),
            "either direction"
        );
    }

    #[test]
    fn intersection_cases() {
        let x = |a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)| {
            segments_intersect(a, b, c, d)
        };
        assert!(x((0.0, 0.0), (2.0, 2.0), (0.0, 2.0), (2.0, 0.0)), "an X");
        assert!(!x((0.0, 0.0), (1.0, 1.0), (3.0, 0.0), (2.0, 1.0)), "apart");
        assert!(
            !x((0.0, 0.0), (2.0, 0.0), (0.0, 1.0), (2.0, 1.0)),
            "parallel"
        );
        assert!(
            x((0.0, 0.0), (2.0, 0.0), (1.0, 0.0), (1.0, 3.0)),
            "T: an endpoint on the other segment"
        );
        assert!(
            x((0.0, 0.0), (2.0, 0.0), (1.0, 0.0), (3.0, 0.0)),
            "collinear and overlapping"
        );
        assert!(
            !x((0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0)),
            "collinear but apart"
        );
        assert!(
            x((0.0, 0.0), (1.0, 0.0), (1.0, 0.0), (1.0, 5.0)),
            "sharing an endpoint"
        );
        assert!(
            !x((0.0, 0.0), (2.0, 0.0), (1.0, 0.5), (1.0, 3.0)),
            "almost a T"
        );
    }

    #[test]
    fn projection_and_distance() {
        let (v, w) = ((0.0, 0.0), (4.0, 0.0));
        assert!((project_along(v, w, (1.0, 3.0)) - 0.25).abs() < 1e-12);
        assert_eq!(
            project_along(v, w, (-5.0, 1.0)),
            0.0,
            "clamped before the start"
        );
        assert_eq!(project_along(v, w, (9.0, 1.0)), 1.0, "clamped past the end");
        assert_eq!(project_along(v, v, (3.0, 3.0)), 0.0, "zero-length segment");
        assert!(
            (distance_to_segment_sq(v, w, (1.0, 3.0)) - 9.0).abs() < 1e-12,
            "beside the middle"
        );
        assert!(
            (distance_to_segment_sq(v, w, (7.0, 4.0)) - 25.0).abs() < 1e-12,
            "past the end: to the endpoint"
        );
        assert_eq!(distance_to_segment_sq(v, w, (2.0, 0.0)), 0.0, "on it");
    }

    fn vertex(angle: f64) -> Vertex {
        Vertex {
            id: 0,
            x: 10.0,
            z: -5.0,
            angle,
            length: 2.7,
            distance: 0,
        }
    }

    #[test]
    fn first_step_goes_straight_with_one_roll() {
        let mut rng = Rng::new(3);
        let next = compute_next(&mut rng, &vertex(FRAC_PI_2), 2.7, 0, 42);
        assert_eq!(next.angle, FRAC_PI_2);
        assert_eq!((next.id, next.distance), (42, 1));
        assert!(next.length >= 2.7 * 0.92 && next.length <= 2.7);
        assert!(
            (next.x - 10.0).abs() < 1e-9 && (next.z - (-5.0 + next.length)).abs() < 1e-9,
            "straight along +z"
        );
        let mut expected = Rng::new(3);
        expected.next_f64();
        assert_eq!(
            rng.next_u64(),
            expected.next_u64(),
            "the mouth step should make exactly one roll"
        );
    }

    #[test]
    fn later_steps_wander_both_ways() {
        let mut rng = Rng::new(8);
        let (mut left, mut right) = (false, false);
        for _ in 0..200 {
            let prev = Vertex {
                distance: 3,
                ..vertex(1.0)
            };
            let next = compute_next(&mut rng, &prev, 2.0, 3, 1);
            let turn = next.angle - 1.0;
            assert!((0.2..=0.7).contains(&turn.abs()), "turn {turn}");
            left |= turn > 0.0;
            right |= turn < 0.0;
            assert_eq!(next.distance, 4);
            let step = ((next.x - prev.x).powi(2) + (next.z - prev.z).powi(2)).sqrt();
            assert!((step - next.length).abs() < 1e-9 && (2.0 * 0.92..=2.0).contains(&next.length));
            assert!((next.x - (prev.x + next.angle.cos() * next.length)).abs() < 1e-9);
            assert!((next.z - (prev.z + next.angle.sin() * next.length)).abs() < 1e-9);
        }
        assert!(left && right);
    }

    #[test]
    fn builders_grow_a_tree_inland() {
        // Everything with x > 0 is legal land; rivers start at the origin heading +x.
        let legal = |_prev: &Vertex, next: &Vertex| next.x > 0.5;
        let builders = (0..3)
            .map(|i| {
                RiverBuilder::new(
                    i,
                    Rng::new(i as u64 + 1),
                    0.0,
                    i as f64 * 30.0,
                    0.0,
                    2.7,
                    17,
                    0.8,
                )
            })
            .collect();
        let rivers = build_all(builders, &legal);
        let edges: Vec<Edge> = rivers
            .iter()
            .flat_map(|r| r.edges.iter().copied())
            .collect();
        assert!(edges.len() > 30, "only {} edges", edges.len());
        // No two edges cross, except where they share a vertex.
        for (i, a) in edges.iter().enumerate() {
            for b in &edges[i + 1..] {
                let shared = [a.source.id, a.drain.id]
                    .iter()
                    .any(|id| *id == b.source.id || *id == b.drain.id);
                if !shared {
                    assert!(
                        !segments_intersect(
                            a.source.pos(),
                            a.drain.pos(),
                            b.source.pos(),
                            b.drain.pos()
                        ),
                        "{a:?} crosses {b:?}"
                    );
                }
            }
        }
        // Every edge's drain is either the mouth or another edge's source: it's a connected tree.
        for river in &rivers {
            for e in &river.edges {
                let attached = e.drain.id == river.mouth().id
                    || river.edges.iter().any(|o| o.source.id == e.drain.id);
                assert!(attached, "edge {e:?} is floating");
            }
        }
    }
}
