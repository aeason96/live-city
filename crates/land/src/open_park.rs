//! Park on open ground: land off the lots that the city keeps green, where
//! a park reaches past the lots along its street, or fills land no lot
//! covers (a block's empty middle).
//!
//! It is kept as polygons, not as a raster: a stroke of the park brush
//! adds a disc of ground minus whatever else stands there (streets, lots,
//! stations, water), so its edges run exactly along the lots and streets
//! beside it, at any angle, and a park lot and the open ground beside it
//! meet without a seam or an overlap. Shapes are combined with exact
//! polygon operations (`geo`), which are deterministic.

use geo::{
    Area, BooleanOps, BoundingRect, Contains, Coord, LineString, MultiPolygon, Point, Polygon,
    TriangulateEarcut,
};
use lc_network::NodeId;

pub type P = [f32; 2];

/// Pieces smaller than this are dropped after every change, m²: the
/// slivers polygon operations leave where edges nearly meet.
pub const MIN_PIECE_M2: f64 = 1.0;

/// Open ground counts as park at the street corner nearest it, sampled
/// on a grid this fine, metres.
pub const SHARE_STEP_M: f32 = 5.0;

/// One connected piece of park on open ground.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OpenPark {
    /// Its outline, counter-clockwise, not closed.
    pub outer: Vec<P>,
    /// Holes in it (a lot or a station standing inside), clockwise.
    #[serde(default)]
    pub holes: Vec<Vec<P>>,
    /// Where its area counts as park: (street corner, m²), by corner.
    #[serde(default)]
    pub share: Vec<(NodeId, f32)>,
}

fn ring(points: &[P]) -> LineString<f64> {
    LineString::from(
        points
            .iter()
            .map(|p| Coord {
                x: p[0] as f64,
                y: p[1] as f64,
            })
            .collect::<Vec<_>>(),
    )
}

fn unring(l: &LineString<f64>) -> Vec<P> {
    let mut out: Vec<P> = l.coords().map(|c| [c.x as f32, c.y as f32]).collect();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// A convex or concave outline as a polygon.
pub fn polygon(points: &[P]) -> Polygon<f64> {
    Polygon::new(ring(points), Vec::new())
}

/// A regular polygon of `sides` round `c`, as a brush.
pub fn disc(c: P, r: f32, sides: usize) -> Polygon<f64> {
    let pts: Vec<P> = (0..sides)
        .map(|k| {
            let a = k as f32 * std::f32::consts::TAU / sides as f32;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect();
    polygon(&pts)
}

/// Every piece as one shape.
pub fn shape_of(parks: &[OpenPark]) -> MultiPolygon<f64> {
    MultiPolygon::new(parks.iter().map(OpenPark::polygon).collect())
}

/// The pieces of `shape` big enough to keep, in a fixed order (by their
/// lowest corner), with no shares yet.
pub fn parks_of(shape: &MultiPolygon<f64>) -> Vec<OpenPark> {
    let mut out: Vec<OpenPark> = shape
        .0
        .iter()
        .filter(|p| p.unsigned_area() >= MIN_PIECE_M2)
        .map(|p| {
            let mut outer = unring(p.exterior());
            if signed_area(&outer) < 0.0 {
                outer.reverse();
            }
            let holes = p
                .interiors()
                .iter()
                .map(|h| {
                    let mut h = unring(h);
                    if signed_area(&h) > 0.0 {
                        h.reverse();
                    }
                    h
                })
                .filter(|h| signed_area(h).abs() >= MIN_PIECE_M2 as f32)
                .collect();
            OpenPark {
                outer,
                holes,
                share: Vec::new(),
            }
        })
        .collect();
    let key = |p: &OpenPark| {
        p.outer.iter().fold([f32::MAX; 2], |m, q| {
            if (q[1], q[0]) < (m[1], m[0]) {
                *q
            } else {
                m
            }
        })
    };
    out.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        (ka[1], ka[0])
            .partial_cmp(&(kb[1], kb[0]))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

fn signed_area(r: &[P]) -> f32 {
    let mut s = 0.0;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        s += a[0] * b[1] - b[0] * a[1];
    }
    s / 2.0
}

/// `shape` with `add` joined on.
pub fn union(shape: &MultiPolygon<f64>, add: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    shape.union(add)
}

/// All of `polys` as one shape, overlaps joined. (A shape handed to
/// [`union`] or [`minus`] must not overlap itself: the polygon operations
/// count crossings, so two overlapping pieces would cancel out.)
pub fn union_all(polys: Vec<Polygon<f64>>) -> MultiPolygon<f64> {
    let mut parts: Vec<MultiPolygon<f64>> = polys
        .into_iter()
        .map(|p| MultiPolygon::new(vec![p]))
        .collect();
    while parts.len() > 1 {
        let mut next = Vec::with_capacity(parts.len().div_ceil(2));
        let mut it = parts.into_iter();
        while let Some(a) = it.next() {
            next.push(match it.next() {
                Some(b) => a.union(&b),
                None => a,
            });
        }
        parts = next;
    }
    parts.pop().unwrap_or_else(|| MultiPolygon::new(Vec::new()))
}

/// `shape` with `cut` taken out.
pub fn minus(shape: &MultiPolygon<f64>, cut: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    if cut.0.is_empty() {
        return shape.clone();
    }
    shape.difference(cut)
}

/// The area `a` and `b` share, m².
pub fn overlap_m2(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> f64 {
    a.intersection(b).unsigned_area()
}

impl OpenPark {
    pub fn polygon(&self) -> Polygon<f64> {
        Polygon::new(
            ring(&self.outer),
            self.holes.iter().map(|h| ring(h)).collect(),
        )
    }

    pub fn area_m2(&self) -> f32 {
        self.polygon().unsigned_area() as f32
    }

    /// Whether `p` lies in the park.
    pub fn contains(&self, p: P) -> bool {
        self.polygon()
            .contains(&Point::new(p[0] as f64, p[1] as f64))
    }

    /// `[min_x, min_y, max_x, max_y]`.
    pub fn bounds(&self) -> [f32; 4] {
        self.polygon().bounding_rect().map_or([0.0; 4], |r| {
            [
                r.min().x as f32,
                r.min().y as f32,
                r.max().x as f32,
                r.max().y as f32,
            ]
        })
    }

    /// The park as triangles, which tile it exactly.
    pub fn triangles(&self) -> Vec<[P; 3]> {
        self.polygon()
            .earcut_triangles()
            .into_iter()
            .map(|t| {
                let c = |c: Coord<f64>| [c.x as f32, c.y as f32];
                [c(t.v1()), c(t.v2()), c(t.v3())]
            })
            .collect()
    }

    /// Points on a [`SHARE_STEP_M`] grid that lie in the park, each
    /// standing for that much ground (at least one point, its first
    /// corner, so a sliver still counts somewhere).
    pub fn samples(&self) -> Vec<P> {
        let poly = self.polygon();
        let [x0, y0, x1, y1] = self.bounds();
        let s = SHARE_STEP_M;
        let mut out = Vec::new();
        let mut y = (y0 / s).floor() * s + s / 2.0;
        while y < y1 {
            let mut x = (x0 / s).floor() * s + s / 2.0;
            while x < x1 {
                if poly.contains(&Point::new(x as f64, y as f64)) {
                    out.push([x, y]);
                }
                x += s;
            }
            y += s;
        }
        if out.is_empty() {
            out.extend(self.outer.first().copied());
        }
        out
    }

    /// Splits the park's area between street corners: each sample point
    /// counts at the corner `nearest` gives it.
    pub fn share_by(&mut self, nearest: impl Fn(P) -> Option<NodeId>) {
        let samples = self.samples();
        let each = self.area_m2() / samples.len().max(1) as f32;
        let mut by: std::collections::BTreeMap<NodeId, f32> = Default::default();
        for p in samples {
            if let Some(n) = nearest(p) {
                *by.entry(n).or_default() += each;
            }
        }
        self.share = by.into_iter().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f32, y: f32, s: f32) -> Vec<P> {
        vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]]
    }

    #[test]
    fn strokes_join_into_one_park_and_cuts_leave_holes() {
        let a = MultiPolygon::new(vec![polygon(&square(0.0, 0.0, 10.0))]);
        let b = MultiPolygon::new(vec![polygon(&square(5.0, 5.0, 10.0))]);
        let parks = parks_of(&union(&a, &b));
        assert_eq!(parks.len(), 1);
        assert!((parks[0].area_m2() - 175.0).abs() < 1e-3);
        // A lot inside the park becomes a hole.
        let lot = MultiPolygon::new(vec![polygon(&square(2.0, 2.0, 3.0))]);
        let cut = parks_of(&minus(&shape_of(&parks), &lot));
        assert_eq!(cut.len(), 1);
        assert_eq!(cut[0].holes.len(), 1);
        assert!((cut[0].area_m2() - 166.0).abs() < 1e-3);
        assert!(!cut[0].contains([3.5, 3.5]) && cut[0].contains([1.0, 1.0]));
        // Triangles tile it exactly.
        let t: f32 = cut[0]
            .triangles()
            .iter()
            .map(|[p, q, r]| {
                ((q[0] - p[0]) * (r[1] - p[1]) - (r[0] - p[0]) * (q[1] - p[1])).abs() / 2.0
            })
            .sum();
        assert!((t - 166.0).abs() < 1e-2, "{t}");
        // A cut right through splits it in two.
        let street = MultiPolygon::new(vec![polygon(&[
            [-1.0, 6.0],
            [20.0, 6.0],
            [20.0, 9.0],
            [-1.0, 9.0],
        ])]);
        assert_eq!(parks_of(&minus(&shape_of(&parks), &street)).len(), 2);
        // Two overlapping cuts take out what either covers.
        let cuts = union_all(vec![
            polygon(&square(0.0, 0.0, 6.0)),
            polygon(&square(3.0, 3.0, 6.0)),
        ]);
        let left: f32 = parks_of(&minus(&shape_of(&parks), &cuts))
            .iter()
            .map(OpenPark::area_m2)
            .sum();
        assert!((left - (175.0 - 63.0)).abs() < 1e-3, "{left}");
    }

    #[test]
    fn shares_add_up_to_the_area() {
        let mut p = parks_of(&MultiPolygon::new(vec![disc([0.0, 0.0], 20.0, 24)])).remove(0);
        p.share_by(|q| Some(if q[0] < 0.0 { 1 } else { 2 }));
        let total: f32 = p.share.iter().map(|s| s.1).sum();
        assert!((total - p.area_m2()).abs() < 1e-2);
        assert_eq!(p.share.len(), 2);
        assert!((p.share[0].1 - p.share[1].1).abs() < 0.1 * p.area_m2());
    }
}
