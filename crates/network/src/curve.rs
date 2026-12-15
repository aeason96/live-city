//! Road shapes the player can draw, and how a shape becomes street nodes.
//!
//! The network is made of straight segments between nodes, so a curved
//! road is a chain of short straight streets that follows the curve. The
//! chain is fine enough that the simulation sees the curve's true length
//! (a chord at most [`MAX_TURN_DEG`] across loses under 0.2% of the arc)
//! and coarse enough not to flood the map with nodes: no piece is shorter
//! than [`MIN_PIECE_M`]. Vertices are spread evenly by a mix of distance
//! and turning, so tight bends get more of them than gentle ones.
//!
//! Every routine here is pure geometry: [`Shape::vertices`] gives the
//! points, and [`crate::streetmap::StreetMap::draw_path`] turns them into
//! streets with junctions and blocks.

use crate::streetmap::MAX_BLOCK_M;

type P = [f32; 2];

/// Most a road may turn at one node of a curve, degrees.
pub const MAX_TURN_DEG: f32 = 10.0;
/// Shortest piece a curve is cut into, metres.
pub const MIN_PIECE_M: f32 = 6.0;
/// Smallest circle that can be drawn, metres of radius.
pub const MIN_RADIUS_M: f32 = 10.0;
/// Largest circle that can be drawn, metres of radius.
pub const MAX_RADIUS_M: f32 = 2_000.0;

/// A road as the player drew it.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A straight road between two points.
    Straight { from: P, to: P },
    /// A smooth bend from `from` to `to` that leaves `from` heading for
    /// `control` and arrives at `to` coming from it: a quadratic curve.
    Bend { from: P, control: P, to: P },
    /// A smooth road through every point in order (a centripetal
    /// Catmull-Rom spline, which never loops or overshoots between
    /// points).
    Freeform(Vec<P>),
    /// A closed ring of streets round `centre`.
    Circle { centre: P, radius: f32 },
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn dist(a: P, b: P) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn lerp(a: P, b: P, t: f32) -> P {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

impl Shape {
    /// True for a shape that ends where it starts.
    pub fn is_closed(&self) -> bool {
        matches!(self, Shape::Circle { .. })
    }

    /// A fine polyline along the shape (about a metre apart or finer), not
    /// yet thinned to street nodes. Empty for a shape that cannot be
    /// built (a circle too small or too large, a non-finite point). A
    /// closed shape repeats its first point at the end.
    pub fn dense(&self) -> Vec<P> {
        let ok = |p: &P| p[0].is_finite() && p[1].is_finite();
        match self {
            Shape::Straight { from, to } => {
                if ok(from) && ok(to) {
                    vec![*from, *to]
                } else {
                    Vec::new()
                }
            }
            Shape::Bend { from, control, to } => {
                if ![from, control, to].into_iter().all(ok) {
                    return Vec::new();
                }
                let len = dist(*from, *control) + dist(*control, *to);
                let n = (len.ceil() as usize).clamp(16, 4_096);
                (0..=n)
                    .map(|k| {
                        let t = k as f32 / n as f32;
                        lerp(lerp(*from, *control, t), lerp(*control, *to, t), t)
                    })
                    .collect()
            }
            Shape::Freeform(points) => {
                let mut pts: Vec<P> = Vec::with_capacity(points.len());
                for p in points {
                    if !ok(p) {
                        return Vec::new();
                    }
                    // Repeated clicks on one spot add nothing.
                    if pts.last().is_none_or(|q| dist(*q, *p) > 0.5) {
                        pts.push(*p);
                    }
                }
                catmull_rom(&pts)
            }
            Shape::Circle { centre, radius } => {
                if !ok(centre) || !(MIN_RADIUS_M..=MAX_RADIUS_M).contains(radius) {
                    return Vec::new();
                }
                let n = ((std::f32::consts::TAU * radius).ceil() as usize).clamp(64, 4_096);
                (0..=n)
                    .map(|k| {
                        // Start due east and go round anticlockwise; the
                        // last point is exactly the first.
                        let a = std::f32::consts::TAU * (k % n) as f32 / n as f32;
                        [centre[0] + radius * a.cos(), centre[1] + radius * a.sin()]
                    })
                    .collect()
            }
        }
    }

    /// The points the road's nodes go at, in order. A straight road is its
    /// two ends (the map cuts it into blocks); a curve is thinned so each
    /// node turns at most [`MAX_TURN_DEG`], no piece is longer than a block
    /// or shorter than [`MIN_PIECE_M`]. A closed shape repeats its first
    /// point at the end. Empty if the shape cannot be built.
    pub fn vertices(&self) -> Vec<P> {
        let dense = self.dense();
        if dense.len() <= 2 {
            return dense;
        }
        thin(&dense, self.is_closed())
    }
}

/// Points along a centripetal Catmull-Rom spline through `pts`, roughly a
/// metre apart. The two ends are extended straight so the road leaves its
/// first point heading for the second.
fn catmull_rom(pts: &[P]) -> Vec<P> {
    match pts.len() {
        0 | 1 => return Vec::new(),
        2 => return pts.to_vec(),
        _ => {}
    }
    let n = pts.len();
    let ext = |a: P, b: P| [2.0 * a[0] - b[0], 2.0 * a[1] - b[1]];
    let get = |i: isize| -> P {
        if i < 0 {
            ext(pts[0], pts[1])
        } else if i as usize >= n {
            ext(pts[n - 1], pts[n - 2])
        } else {
            pts[i as usize]
        }
    };
    let mut out = vec![pts[0]];
    for i in 0..n - 1 {
        let (p0, p1, p2, p3) = (
            get(i as isize - 1),
            get(i as isize),
            get(i as isize + 1),
            get(i as isize + 2),
        );
        // Centripetal knots: spacing grows with the square root of each
        // chord, which keeps the curve from looping on uneven clicks.
        let knot = |a: P, b: P| dist(a, b).sqrt().max(1e-3);
        let t0 = 0.0;
        let t1 = t0 + knot(p0, p1);
        let t2 = t1 + knot(p1, p2);
        let t3 = t2 + knot(p2, p3);
        let steps = (dist(p1, p2).ceil() as usize).clamp(8, 2_048);
        for k in 1..=steps {
            let t = t1 + (t2 - t1) * k as f32 / steps as f32;
            let a1 = lerp(p0, p1, (t - t0) / (t1 - t0));
            let a2 = lerp(p1, p2, (t - t1) / (t2 - t1));
            let a3 = lerp(p2, p3, (t - t2) / (t3 - t2));
            let b1 = lerp(a1, a2, (t - t0) / (t2 - t0));
            let b2 = lerp(a2, a3, (t - t1) / (t3 - t1));
            out.push(lerp(b1, b2, (t - t1) / (t2 - t1)));
        }
        // Land exactly on the clicked point.
        *out.last_mut().unwrap() = p2;
    }
    out
}

/// Thins a fine polyline to street nodes: spread evenly by "effort", one
/// unit per block of length plus one per [`MAX_TURN_DEG`] of turning, so
/// every piece has at most one unit of each.
fn thin(dense: &[P], closed: bool) -> Vec<P> {
    let max_turn = MAX_TURN_DEG.to_radians();
    // Effort, length and turning reached at each dense point.
    let mut effort = vec![0f32; dense.len()];
    let mut length = 0f32;
    let mut turn = 0f32;
    let mut prev_dir: Option<P> = None;
    for i in 1..dense.len() {
        let d = sub(dense[i], dense[i - 1]);
        let l = d[0].hypot(d[1]);
        if l > 1e-6 {
            let dir = [d[0] / l, d[1] / l];
            if let Some(p) = prev_dir {
                let cross = p[0] * dir[1] - p[1] * dir[0];
                let dot = p[0] * dir[0] + p[1] * dir[1];
                turn += cross.atan2(dot).abs();
            }
            prev_dir = Some(dir);
            length += l;
        }
        effort[i] = length / MAX_BLOCK_M + turn / max_turn;
    }
    let total = *effort.last().unwrap();
    let most = ((length / MIN_PIECE_M).floor() as usize).max(if closed { 3 } else { 1 });
    let pieces = (total.ceil() as usize).clamp(if closed { 3 } else { 1 }, most);
    let mut out = Vec::with_capacity(pieces + 1);
    out.push(dense[0]);
    let mut j = 1;
    for k in 1..pieces {
        let target = total * k as f32 / pieces as f32;
        while j + 1 < dense.len() && effort[j] < target {
            j += 1;
        }
        let (e0, e1) = (effort[j - 1], effort[j]);
        let t = if e1 > e0 {
            ((target - e0) / (e1 - e0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(lerp(dense[j - 1], dense[j], t));
    }
    out.push(*dense.last().unwrap());
    out
}

/// Total length of a polyline, metres.
pub fn polyline_length(points: &[P]) -> f32 {
    points.windows(2).map(|w| dist(w[0], w[1])).sum()
}

/// Largest turn at any interior vertex of a polyline (and at the seam of a
/// closed one), degrees.
pub fn max_turn_deg(points: &[P], closed: bool) -> f32 {
    let mut worst = 0f32;
    let n = points.len();
    let turn_at = |a: P, b: P, c: P| {
        let (u, v) = (sub(b, a), sub(c, b));
        let cross = u[0] * v[1] - u[1] * v[0];
        let dot = u[0] * v[0] + u[1] * v[1];
        cross.atan2(dot).abs().to_degrees()
    };
    for i in 1..n.saturating_sub(1) {
        worst = worst.max(turn_at(points[i - 1], points[i], points[i + 1]));
    }
    if closed && n >= 3 {
        worst = worst.max(turn_at(points[n - 2], points[0], points[1]));
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[test]
    fn a_circle_becomes_a_fine_ring_of_true_length() {
        let s = Shape::Circle {
            centre: [100.0, 50.0],
            radius: 80.0,
        };
        let v = s.vertices();
        assert_eq!(v.first(), v.last(), "closed");
        // 360 degrees at under 10 per node, plus a little for length.
        assert!((37..=44).contains(&v.len()), "{}", v.len());
        for p in &v {
            assert!((dist(*p, [100.0, 50.0]) - 80.0).abs() < 0.01);
        }
        let true_len = 2.0 * PI * 80.0;
        let len = polyline_length(&v);
        assert!(
            len < true_len && len > true_len * 0.998,
            "{len} vs {true_len}"
        );
        assert!(max_turn_deg(&v, true) <= MAX_TURN_DEG + 0.05);
    }

    #[test]
    fn small_circles_keep_pieces_long_enough() {
        let s = Shape::Circle {
            centre: [0.0, 0.0],
            radius: 12.0,
        };
        let v = s.vertices();
        for w in v.windows(2) {
            assert!(dist(w[0], w[1]) >= MIN_PIECE_M - 0.01);
        }
        assert!(v.len() >= 4);
        assert!(Shape::Circle {
            centre: [0.0, 0.0],
            radius: 5.0
        }
        .vertices()
        .is_empty());
    }

    #[test]
    fn a_bend_turns_smoothly_and_hits_its_ends() {
        // A quarter turn: east along y=0, then north up x=200.
        let s = Shape::Bend {
            from: [0.0, 0.0],
            control: [200.0, 0.0],
            to: [200.0, 200.0],
        };
        let v = s.vertices();
        assert_eq!(v[0], [0.0, 0.0]);
        assert_eq!(*v.last().unwrap(), [200.0, 200.0]);
        assert!(max_turn_deg(&v, false) <= MAX_TURN_DEG * 1.2);
        // Leaves heading east and arrives heading north.
        let d0 = sub(v[1], v[0]);
        let d1 = sub(v[v.len() - 1], v[v.len() - 2]);
        assert!(d0[1].abs() < d0[0] * 0.2);
        assert!(d1[0].abs() < d1[1] * 0.2);
        for w in v.windows(2) {
            let l = dist(w[0], w[1]);
            assert!(
                (MIN_PIECE_M - 0.01..=MAX_BLOCK_M + 0.01).contains(&l),
                "{l}"
            );
        }
    }

    #[test]
    fn a_nearly_straight_bend_stays_in_blocks() {
        let s = Shape::Bend {
            from: [0.0, 0.0],
            control: [500.0, 1.0],
            to: [1000.0, 0.0],
        };
        let v = s.vertices();
        // About ten blocks, not a node every few metres.
        assert!((10..=12).contains(&(v.len() - 1)), "{}", v.len());
    }

    #[test]
    fn freeform_passes_through_every_point() {
        let clicks = vec![[0.0, 0.0], [100.0, 40.0], [220.0, 0.0], [300.0, 90.0]];
        let dense = Shape::Freeform(clicks.clone()).dense();
        for c in &clicks {
            let nearest = dense.iter().map(|p| dist(*p, *c)).fold(f32::MAX, f32::min);
            assert!(nearest < 1e-3, "misses {c:?} by {nearest}");
        }
        let v = Shape::Freeform(clicks).vertices();
        assert!(max_turn_deg(&v, false) <= MAX_TURN_DEG * 1.5);
        // Two points are a straight road.
        assert_eq!(
            Shape::Freeform(vec![[0.0, 0.0], [10.0, 0.0], [10.0, 0.0]]).vertices(),
            vec![[0.0, 0.0], [10.0, 0.0]]
        );
    }

    #[test]
    fn bad_input_builds_nothing() {
        assert!(Shape::Freeform(vec![[0.0, 0.0]]).vertices().is_empty());
        assert!(Shape::Bend {
            from: [0.0, f32::NAN],
            control: [1.0, 1.0],
            to: [2.0, 0.0]
        }
        .vertices()
        .is_empty());
    }
}
