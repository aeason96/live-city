//! Lots along street frontages: perimeter blocks.
//!
//! Every block (a face of the planar street network) is lined with narrow,
//! deep lots that face the street and start right behind its sidewalk. So
//! buildings can stand wall to wall along a street, with yards or
//! courtyards behind them, as in a European city block.
//!
//! The layout walks each street side as a half-edge with its block on the
//! left. Along it, lots of about [`LotParams::frontage_m`] are cut between
//! the block's corners. At a corner the street arriving there keeps the
//! corner lot and the street leaving it starts after that lot's depth.
//! Depth is capped at half the distance to the street behind, so lots from
//! opposite sides of a narrow block meet in the middle rather than
//! overlapping. A final check drops any lot that would still overlap a
//! street or another lot (odd angles, dead ends), so the result is always
//! clean.

use lc_network::NodeId;

/// A straight street segment between two nodes. `setback_m` is the distance
/// from its centre line to where lots may start: half the carriageway plus
/// the sidewalk. `frontage` is false for streets nothing faces, such as
/// expressways. `lot_frontage_m` overrides [`LotParams::frontage_m`] for
/// lots facing this street, such as the narrow shopfronts of an alley.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreetSide {
    pub a: NodeId,
    pub b: NodeId,
    pub setback_m: f32,
    pub frontage: bool,
    pub lot_frontage_m: Option<f32>,
}

/// One lot: a rectangle whose front edge runs from `front[0]` to `front[1]`
/// along the street, reaching `depth_m` back from the street on the left
/// of that direction (x east, y north).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lot {
    /// The nearer end of the street it faces: its front door node.
    pub node: NodeId,
    /// The street it faces, by its two end nodes.
    pub street: [NodeId; 2],
    pub front: [[f32; 2]; 2],
    pub depth_m: f32,
}

impl Lot {
    pub fn frontage_m(&self) -> f32 {
        let [p, q] = self.front;
        (q[0] - p[0]).hypot(q[1] - p[1])
    }

    pub fn area_m2(&self) -> f32 {
        self.frontage_m() * self.depth_m
    }

    /// Corners in order: front start, front end, back end, back start.
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let [p, q] = self.front;
        let len = self.frontage_m().max(1e-6);
        let (nx, ny) = (-(q[1] - p[1]) / len, (q[0] - p[0]) / len);
        let (bx, by) = (nx * self.depth_m, ny * self.depth_m);
        [p, q, [q[0] + bx, q[1] + by], [p[0] + bx, p[1] + by]]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LotParams {
    /// Preferred width along the street.
    pub frontage_m: f32,
    /// Narrowest lot worth keeping.
    pub min_frontage_m: f32,
    /// Preferred depth back from the street.
    pub depth_m: f32,
    /// Shallowest lot worth keeping.
    pub min_depth_m: f32,
}

impl Default for LotParams {
    fn default() -> Self {
        LotParams {
            frontage_m: 14.0,
            min_frontage_m: 6.0,
            depth_m: 28.0,
            min_depth_m: 8.0,
        }
    }
}

type P = [f32; 2];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: P, s: f32) -> P {
    [a[0] * s, a[1] * s]
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P, b: P) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: P) -> f32 {
    a[0].hypot(a[1])
}
fn unit(a: P) -> P {
    mul(a, 1.0 / len(a).max(1e-9))
}
/// Left normal of a direction.
fn left(d: P) -> P {
    [-d[1], d[0]]
}

/// Interior angle at a corner, radians in (0, 2π): turning from direction
/// `back` (pointing back along the arriving street) clockwise to `out`
/// (along the leaving street). 90° for a square block corner, 180° along a
/// straight street.
fn interior_angle(back: P, out: P) -> f32 {
    let a = cross(out, back).atan2(dot(back, out));
    if a <= 0.0 {
        a + std::f32::consts::TAU
    } else {
        a
    }
}

/// How far along a street lots must start so they clear lots of depth `d`
/// that the previous street keeps at the shared corner (interior angle
/// `alpha`).
fn trim_after_corner(alpha: f32, d: f32) -> f32 {
    let deg = alpha.to_degrees();
    if deg >= 179.0 {
        return 0.0;
    }
    let (s, c) = alpha.sin_cos();
    if deg <= 90.0 {
        d * (1.0 + c.max(0.0)) / s.max(0.05)
    } else {
        // Past a right angle the two strips only overlap near the corner.
        (d / s.max(0.05)).min(d * s / (-c).max(1e-3))
    }
}

/// How far back from an acute corner a lot of depth `d` must stop so its
/// back corner does not cross the other street.
fn trim_before_acute(alpha: f32, d: f32) -> f32 {
    if alpha.to_degrees() >= 90.0 {
        0.0
    } else {
        d / alpha.tan().max(0.05)
    }
}

/// Where two offset lines `p + t·u` and `q + s·v` meet, if not parallel.
fn meet(p: P, u: P, q: P, v: P) -> Option<P> {
    let den = cross(u, v);
    if den.abs() < 0.05 {
        return None;
    }
    let t = cross(sub(q, p), v) / den;
    Some(add(p, mul(u, t)))
}

/// Lays out lots along every street side with frontage. `positions` are
/// node positions in metres. Deterministic: the order follows `streets`.
pub fn frontage_lots(
    positions: &[[f32; 2]],
    streets: &[StreetSide],
    params: LotParams,
) -> Vec<Lot> {
    let n = positions.len();
    // Half-edges: 2i is a -> b, 2i + 1 is b -> a.
    let he_count = streets.len() * 2;
    let from = |h: usize| {
        let s = &streets[h / 2];
        if h.is_multiple_of(2) {
            s.a
        } else {
            s.b
        }
    };
    let to = |h: usize| from(h ^ 1);
    let pos = |v: NodeId| positions[v as usize];
    let dir = |h: usize| unit(sub(pos(to(h)), pos(from(h))));
    let usable = |i: usize| {
        let s = &streets[i];
        s.a != s.b && len(sub(pos(s.b), pos(s.a))) > 0.5
    };

    // Outgoing half-edges around each node, sorted counter-clockwise.
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); n];
    for h in 0..he_count {
        if usable(h / 2) {
            around[from(h) as usize].push(h);
        }
    }
    for list in &mut around {
        list.sort_by(|&x, &y| {
            let (dx, dy) = (dir(x), dir(y));
            dx[1]
                .atan2(dx[0])
                .total_cmp(&dy[1].atan2(dy[0]))
                .then(x.cmp(&y))
        });
    }
    // With the block on the left of h (u -> v), the next side of that block
    // leaves v as the first half-edge clockwise from v -> u.
    let next = |h: usize| -> usize {
        let list = &around[to(h) as usize];
        let i = list.iter().position(|&x| x == h ^ 1).unwrap();
        list[(i + list.len() - 1) % list.len()]
    };
    let mut prev = vec![usize::MAX; he_count];
    let links: Vec<(usize, usize)> = (0..he_count)
        .filter(|&h| usable(h / 2))
        .map(|h| (h, next(h)))
        .collect();
    for (h, n) in links {
        prev[n] = h;
    }

    let offset_line = |h: usize| -> (P, P) {
        let s = &streets[h / 2];
        let d = dir(h);
        (add(pos(from(h)), mul(left(d), s.setback_m)), d)
    };

    let grid = Grid::new(positions, streets);
    let mut lots: Vec<Lot> = Vec::new();
    let mut lot_grid: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();

    for (h, &hp) in prev.iter().enumerate() {
        let i = h / 2;
        if !usable(i) || !streets[i].frontage {
            continue;
        }
        let d = dir(h);
        let (o, _) = offset_line(h);
        let length = len(sub(pos(to(h)), pos(from(h))));
        let hn = next(h);
        // Corner angles at the start and end of this side.
        let alpha_start = interior_angle(dir(hp ^ 1), d);
        let alpha_end = interior_angle(mul(d, -1.0), dir(hn));
        // Where the usable frontage line starts and ends, in metres along it.
        let corner = |other: usize, alpha: f32, at_end: bool| -> f32 {
            let deg = alpha.to_degrees();
            if !(10.0..=350.0).contains(&deg) || (179.0..=181.0).contains(&deg) {
                // Dead end or straight on: stop level with the node.
                return if at_end { length } else { 0.0 };
            }
            let (q, v) = offset_line(other);
            match meet(o, d, q, v) {
                Some(m) => dot(sub(m, o), d),
                None => {
                    if at_end {
                        length
                    } else {
                        0.0
                    }
                }
            }
        };
        let mut s0 = corner(hp, alpha_start, false);
        let mut s1 = corner(hn, alpha_end, true);
        // Depth for this side: at most half the way across the block,
        // measured from the middle of the side.
        let mid = add(o, mul(d, 0.5 * (s0 + s1)));
        let depth = params
            .depth_m
            .min(0.5 * grid.ray(mid, left(d), i, 2.0 * params.depth_m + 30.0));
        if depth < params.min_depth_m {
            continue;
        }
        let prev_has_lots = streets[hp / 2].frontage && hp != h ^ 1;
        s0 += if prev_has_lots {
            trim_after_corner(alpha_start, depth)
        } else {
            trim_before_acute(alpha_start, depth)
        };
        s1 -= trim_before_acute(alpha_end, depth);
        // Reflex corners: the offset lines meet behind the node; never run
        // past the street's own ends.
        s0 = s0.max(-streets[i].setback_m);
        s1 = s1.min(length + streets[i].setback_m);
        let run = s1 - s0;
        // A street with its own lot width keeps lots at least 3/4 of it.
        let (frontage, min_frontage) = match streets[i].lot_frontage_m {
            Some(f) => (f, params.min_frontage_m.min(0.75 * f)),
            None => (params.frontage_m, params.min_frontage_m),
        };
        if run < min_frontage {
            continue;
        }
        let count = ((run / frontage).round() as usize).max(1);
        let w = run / count as f32;
        if w < min_frontage {
            continue;
        }
        for k in 0..count {
            let t0 = s0 + w * k as f32;
            let p = add(o, mul(d, t0));
            let q = add(o, mul(d, t0 + w));
            // Depth: at most half the way to the next street behind.
            let mid = mul(add(p, q), 0.5);
            let reach = grid.ray(mid, left(d), i, 2.0 * depth + 30.0);
            let lot_depth = depth.min(reach * 0.5);
            if lot_depth < params.min_depth_m {
                continue;
            }
            let node = if t0 + w * 0.5 < length * 0.5 {
                from(h)
            } else {
                to(h)
            };
            let lot = Lot {
                node,
                street: [streets[i].a, streets[i].b],
                front: [p, q],
                depth_m: lot_depth,
            };
            let rect = lot.corners();
            if grid.hits_street(&rect, i) {
                continue;
            }
            let cells = cells_of(&rect);
            let clash = cells.iter().any(|c| {
                lot_grid.get(c).is_some_and(|ids| {
                    ids.iter()
                        .any(|&j| rects_overlap(&rect, &lots[j].corners()))
                })
            });
            if clash {
                continue;
            }
            for c in cells {
                lot_grid.entry(c).or_default().push(lots.len());
            }
            lots.push(lot);
        }
    }
    lots
}

/// Which existing lots can stay as they are after the streets changed.
/// `old` holds each built lot and how deep its building reaches back from
/// the street. A lot stays if its front still lies along a street that
/// buildings may face, at that street's setback, and nothing of the
/// building reaches into any street: a new alley through a block takes
/// only the land it needs. The lot keeps its depth if that is still clear
/// of every street, else it shrinks to the building. Each kept lot faces
/// the street it now lies along (a street split by a new junction gives
/// it a new pair of end nodes).
pub fn standing_lots(
    positions: &[[f32; 2]],
    streets: &[StreetSide],
    old: &[(Lot, f32)],
) -> Vec<Option<Lot>> {
    let grid = Grid::new(positions, streets);
    old.iter()
        .map(|&(lot, built)| {
            let mid = mul(add(lot.front[0], lot.front[1]), 0.5);
            // The frontage street: the one whose setback line the front
            // runs along, with the lot on its far side.
            // Streets near the front: setbacks are at most a few metres
            // more than the widest street's half width.
            let near = |p: P, r: f32| [sub(p, [r, r]), add(p, [r, r])];
            let mut candidates: Vec<usize> =
                cells_of(&[near(lot.front[0], 15.0), near(lot.front[1], 15.0)].concat())
                    .iter()
                    .flat_map(|c| grid.cells.get(c).into_iter().flatten().copied())
                    .collect();
            candidates.sort_unstable();
            candidates.dedup();
            let own = candidates
                .into_iter()
                .filter(|&i| streets[i].frontage)
                .map(|i| {
                    let (a, b) = grid.segment(i);
                    let d = unit(sub(b, a));
                    // Distance from the street's line (fronts of corner lots
                    // run on past its ends), with the front's middle along it.
                    let off = |p: P| (cross(d, sub(p, a)).abs() - streets[i].setback_m).abs();
                    let t = dot(sub(mid, a), d);
                    let along = (-0.01..=len(sub(b, a)) + 0.01).contains(&t);
                    let err = off(mid).max(off(lot.front[0])).max(off(lot.front[1]));
                    (if along { err } else { f32::MAX }, i)
                })
                .filter(|&(err, _)| err < 0.3)
                .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)))?
                .1;
            let street = [streets[own].a, streets[own].b];
            // The front door opens onto the nearer end of that street.
            let (a, b) = grid.segment(own);
            let node = if len(sub(mid, a)) <= len(sub(mid, b)) {
                street[0]
            } else {
                street[1]
            };
            [lot.depth_m, built.min(lot.depth_m)]
                .into_iter()
                .find_map(|depth| {
                    let l = Lot {
                        node,
                        street,
                        depth_m: depth,
                        ..lot
                    };
                    (!grid.hits_street(&l.corners(), own)).then_some(l)
                })
        })
        .collect()
}

/// The lots in `fresh` that overlap none of `kept`, in order.
pub fn clear_of(fresh: Vec<Lot>, kept: &[Lot]) -> Vec<Lot> {
    let mut cells: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
    for (i, k) in kept.iter().enumerate() {
        for c in cells_of(&k.corners()) {
            cells.entry(c).or_default().push(i);
        }
    }
    fresh
        .into_iter()
        .filter(|l| {
            let r = l.corners();
            !cells_of(&r).iter().any(|c| {
                cells
                    .get(c)
                    .is_some_and(|ks| ks.iter().any(|&k| rects_overlap(&r, &kept[k].corners())))
            })
        })
        .collect()
}

const CELL_M: f32 = 50.0;

fn cells_of(poly: &[P]) -> Vec<(i32, i32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in poly {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let c = |v: f32| (v / CELL_M).floor() as i32;
    let mut out = Vec::new();
    for cx in c(x0)..=c(x1) {
        for cy in c(y0)..=c(y1) {
            out.push((cx, cy));
        }
    }
    out
}

/// Streets bucketed by grid cell for quick nearby lookups.
struct Grid<'a> {
    positions: &'a [[f32; 2]],
    streets: &'a [StreetSide],
    cells: std::collections::BTreeMap<(i32, i32), Vec<usize>>,
}

impl<'a> Grid<'a> {
    fn new(positions: &'a [[f32; 2]], streets: &'a [StreetSide]) -> Grid<'a> {
        let mut cells: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
        for (i, s) in streets.iter().enumerate() {
            let (a, b) = (positions[s.a as usize], positions[s.b as usize]);
            let r = s.setback_m;
            let bbox = [
                [a[0].min(b[0]) - r, a[1].min(b[1]) - r],
                [a[0].max(b[0]) + r, a[1].max(b[1]) + r],
            ];
            for c in cells_of(&bbox) {
                cells.entry(c).or_default().push(i);
            }
        }
        Grid {
            positions,
            streets,
            cells,
        }
    }

    fn segment(&self, i: usize) -> (P, P) {
        let s = &self.streets[i];
        (self.positions[s.a as usize], self.positions[s.b as usize])
    }

    /// Distance along a ray from `o` in unit direction `d` to the setback
    /// line of the first street it meets (other than `skip`), or `max`.
    fn ray(&self, o: P, d: P, skip: usize, max: f32) -> f32 {
        let end = add(o, mul(d, max));
        let mut best = max;
        let mut seen = std::collections::BTreeSet::new();
        for c in cells_of(&[o, end]) {
            // Only cells near the ray's line matter.
            let centre = [(c.0 as f32 + 0.5) * CELL_M, (c.1 as f32 + 0.5) * CELL_M];
            if seg_point_dist(o, end, centre) > CELL_M {
                continue;
            }
            for &i in self.cells.get(&c).into_iter().flatten() {
                if i == skip || !seen.insert(i) {
                    continue;
                }
                let (a, b) = self.segment(i);
                let e = sub(b, a);
                let den = cross(d, e);
                if den.abs() < 1e-6 {
                    continue;
                }
                let t = cross(sub(a, o), e) / den;
                let u = cross(sub(a, o), d) / den;
                if t > 0.0 && (-0.01..=1.01).contains(&u) {
                    // Back off to the setback line, measured along the ray.
                    let sin = (den / len(e)).abs().max(0.2);
                    best = best.min((t - self.streets[i].setback_m / sin).max(0.0));
                }
            }
        }
        best
    }

    /// Does a lot rectangle reach into the corridor of any street (its own
    /// frontage street only counts if it crosses the front line)?
    fn hits_street(&self, rect: &[P; 4], own: usize) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        for c in cells_of(rect) {
            for &i in self.cells.get(&c).into_iter().flatten() {
                if !seen.insert(i) {
                    continue;
                }
                let (a, b) = self.segment(i);
                let r = self.streets[i].setback_m - if i == own { 0.05 } else { 0.25 };
                if seg_poly_dist(a, b, rect) < r {
                    return true;
                }
            }
        }
        false
    }
}

fn seg_point_dist(a: P, b: P, p: P) -> f32 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0);
    len(sub(p, add(a, mul(ab, t))))
}

fn segs_cross(a: P, b: P, c: P, d: P) -> bool {
    let (d1, d2) = (cross(sub(b, a), sub(c, a)), cross(sub(b, a), sub(d, a)));
    let (d3, d4) = (cross(sub(d, c), sub(a, c)), cross(sub(d, c), sub(b, c)));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn seg_seg_dist(a: P, b: P, c: P, d: P) -> f32 {
    if segs_cross(a, b, c, d) {
        return 0.0;
    }
    seg_point_dist(a, b, c)
        .min(seg_point_dist(a, b, d))
        .min(seg_point_dist(c, d, a))
        .min(seg_point_dist(c, d, b))
}

fn inside(poly: &[P; 4], p: P) -> bool {
    // Convex, counter-clockwise.
    (0..4).all(|i| cross(sub(poly[(i + 1) % 4], poly[i]), sub(p, poly[i])) >= 0.0)
}

/// Distance from a segment to a convex quadrilateral (0 if they touch).
fn seg_poly_dist(a: P, b: P, poly: &[P; 4]) -> f32 {
    if inside(poly, a) || inside(poly, b) {
        return 0.0;
    }
    (0..4)
        .map(|i| seg_seg_dist(a, b, poly[i], poly[(i + 1) % 4]))
        .fold(f32::MAX, f32::min)
}

/// Do two rectangles overlap by more than a sliver (touching is fine:
/// neighbours share party walls)?
pub fn rects_overlap(a: &[P; 4], b: &[P; 4]) -> bool {
    const TOL: f32 = 0.05;
    for poly in [a, b] {
        for i in 0..2 {
            let axis = unit(sub(poly[i + 1], poly[i]));
            let proj = |r: &[P; 4]| {
                r.iter()
                    .map(|&p| dot(p, axis))
                    .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
            };
            let (a0, a1) = proj(a);
            let (b0, b1) = proj(b);
            if a1 <= b0 + TOL || b1 <= a0 + TOL {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::rng::Rng;
    use lc_network::streetmap::{StreetKind, StreetMap};

    fn grid(cols: u32, rows: u32, spacing: f32, setback: f32) -> (Vec<P>, Vec<StreetSide>) {
        let id = |c: u32, r: u32| r * cols + c;
        let mut pos = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                pos.push([c as f32 * spacing, r as f32 * spacing]);
            }
        }
        let mut streets = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                if c + 1 < cols {
                    streets.push(StreetSide {
                        a: id(c, r),
                        b: id(c + 1, r),
                        setback_m: setback,
                        frontage: true,
                        lot_frontage_m: None,
                    });
                }
                if r + 1 < rows {
                    streets.push(StreetSide {
                        a: id(c, r),
                        b: id(c, r + 1),
                        setback_m: setback,
                        frontage: true,
                        lot_frontage_m: None,
                    });
                }
            }
        }
        (pos, streets)
    }

    /// The oracle: no lot overlaps another or reaches into a street.
    fn check_clean(pos: &[P], streets: &[StreetSide], lots: &[Lot]) {
        for (i, l) in lots.iter().enumerate() {
            let r = l.corners();
            let own = streets
                .iter()
                .find(|s| [s.a, s.b] == l.street)
                .and_then(|s| s.lot_frontage_m)
                .map_or(6.0, |f| f32::min(6.0, 0.75 * f));
            assert!(
                l.depth_m >= 8.0 && l.frontage_m() >= own - 1e-3,
                "lot {i} too small: {l:?}"
            );
            for (j, m) in lots.iter().enumerate().skip(i + 1) {
                assert!(
                    !rects_overlap(&r, &m.corners()),
                    "lots {i} and {j} overlap: {l:?} {m:?}"
                );
            }
            for s in streets {
                let (a, b) = (pos[s.a as usize], pos[s.b as usize]);
                let d = seg_poly_dist(a, b, &r);
                assert!(
                    d >= s.setback_m - 0.3,
                    "lot {i} is {d} m from a street with setback {}",
                    s.setback_m
                );
            }
        }
    }

    #[test]
    fn square_blocks_are_lined_with_lots() {
        // 3 x 3 blocks of 100 m between centre lines, 6.5 m setbacks.
        let (pos, streets) = grid(4, 4, 100.0, 6.5);
        let lots = frontage_lots(&pos, &streets, LotParams::default());
        check_clean(&pos, &streets, &lots);
        // An inner block is 87 m square. Each side keeps the corner it runs
        // into and starts one lot depth (28 m) past the corner it leaves.
        let centre = [150.0, 150.0];
        let inner: Vec<&Lot> = lots
            .iter()
            .filter(|l| {
                let c = l.corners();
                let m = [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0];
                (m[0] - centre[0]).abs() < 50.0 && (m[1] - centre[1]).abs() < 50.0
            })
            .collect();
        let frontage: f32 = inner.iter().map(|l| l.frontage_m()).sum();
        // Every street-facing metre of the block is a lot front except the
        // corners, which are counted once.
        assert!(
            (frontage - (4.0 * 87.0 - 4.0 * 28.0)).abs() < 1.0,
            "frontage {frontage}"
        );
        // Lots reach back 28 m, leaving a courtyard in the middle.
        assert!(inner.iter().all(|l| (l.depth_m - 28.0).abs() < 1e-3));
        // The outside of the town is built along too.
        assert!(lots.len() > 9 * inner.len());
    }

    #[test]
    fn narrow_blocks_meet_in_the_middle() {
        let (pos, streets) = grid(3, 2, 40.0, 4.0);
        let lots = frontage_lots(&pos, &streets, LotParams::default());
        check_clean(&pos, &streets, &lots);
        // The block is 32 m deep between setbacks: lots on both sides are 16 m.
        let shallow = lots
            .iter()
            .filter(|l| (l.depth_m - 16.0).abs() < 0.5)
            .count();
        assert!(shallow >= 4, "{lots:?}");
    }

    #[test]
    fn expressways_get_no_frontage() {
        let (pos, mut streets) = grid(3, 3, 100.0, 6.5);
        let all = frontage_lots(&pos, &streets, LotParams::default()).len();
        for s in &mut streets {
            s.frontage = false;
        }
        assert_eq!(frontage_lots(&pos, &streets, LotParams::default()).len(), 0);
        assert!(all > 0);
    }

    #[test]
    fn lots_are_clean_on_random_drawn_maps() {
        for seed in 0..25 {
            let mut rng = Rng::new(seed);
            let mut map = StreetMap::default();
            let r = |rng: &mut Rng| (rng.below(600) as f32, rng.below(600) as f32);
            for _ in 0..12 {
                let (x0, y0) = r(&mut rng);
                let (x1, y1) = r(&mut rng);
                let kind = [
                    StreetKind::Local,
                    StreetKind::Avenue,
                    StreetKind::CarFree,
                    StreetKind::Alley,
                ][rng.below(4) as usize];
                map.draw([x0, y0], [x1, y1], kind);
            }
            let pos: Vec<P> = map.nodes.clone();
            let streets: Vec<StreetSide> = map
                .streets
                .iter()
                .map(|s| StreetSide {
                    a: s.a,
                    b: s.b,
                    setback_m: s.kind.setback_m(),
                    frontage: true,
                    lot_frontage_m: s.kind.lot_frontage_m(),
                })
                .collect();
            let lots = frontage_lots(&pos, &streets, LotParams::default());
            check_clean(&pos, &streets, &lots);
            assert!(!lots.is_empty(), "seed {seed}");
        }
    }

    #[test]
    fn an_alley_is_lined_with_narrow_lots() {
        // Two 200 m blocks side by side, split by a north-south alley.
        let mut map = StreetMap::default();
        for y in [0.0, 100.0] {
            map.draw([0.0, y], [400.0, y], StreetKind::Local);
        }
        for x in [0.0, 400.0] {
            map.draw([x, 0.0], [x, 100.0], StreetKind::Local);
        }
        map.draw([200.0, 0.0], [200.0, 100.0], StreetKind::Alley);
        let streets: Vec<StreetSide> = map
            .streets
            .iter()
            .map(|s| StreetSide {
                a: s.a,
                b: s.b,
                setback_m: s.kind.setback_m(),
                frontage: true,
                lot_frontage_m: s.kind.lot_frontage_m(),
            })
            .collect();
        let lots = frontage_lots(&map.nodes, &streets, LotParams::default());
        check_clean(&map.nodes, &streets, &lots);
        let on_alley = |l: &&Lot| {
            map.streets
                .iter()
                .any(|s| [s.a, s.b] == l.street && s.kind == StreetKind::Alley)
        };
        let alley: Vec<&Lot> = lots.iter().filter(on_alley).collect();
        let mean = |v: &[&Lot]| v.iter().map(|l| l.frontage_m()).sum::<f32>() / v.len() as f32;
        let others: Vec<&Lot> = lots.iter().filter(|l| !on_alley(l)).collect();
        // Both sides of the alley, between the corner lots of the streets.
        assert!(alley.len() >= 10, "{} alley lots", alley.len());
        assert!(mean(&alley) < 8.0 && mean(&others) > 12.0);
        // Shopfronts start 2 m from the alley's centre line.
        for l in &alley {
            let x = l.front[0][0];
            assert!((x - 200.0).abs() > 1.9 && (x - 200.0).abs() < 2.1, "{l:?}");
        }
    }

    #[test]
    fn deterministic() {
        let (pos, streets) = grid(5, 4, 100.0, 6.5);
        let a = frontage_lots(&pos, &streets, LotParams::default());
        let b = frontage_lots(&pos, &streets, LotParams::default());
        assert_eq!(a, b);
    }
}
