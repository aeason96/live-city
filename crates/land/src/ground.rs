//! One record of what stands on the ground.
//!
//! Streets, stations, lots (empty, built, or kept by the city as a park or
//! a public building) and park on open ground all take up ground. Each
//! used to check only some of the others when it was placed, so every
//! unchecked pair (a station on a park, park painted under a station)
//! turned into a bug. [`Ground`] holds every claim as a quadrilateral in
//! one spatial index, and [`rule`] says, for every pair, whether a new
//! claim may take ground from an old one or is blocked by it.
//!
//! The record is rebuilt from the city when it is needed (it is a cache,
//! never saved): the city's own lists stay the source of truth.

use crate::parcels::ParcelId;
use std::collections::BTreeMap;

pub type P = [f32; 2];
/// A convex quadrilateral, corners in order.
pub type Quad = [P; 4];

/// Who holds a piece of ground, by its index in the city's own list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Holder {
    /// A street's carriageway and sidewalks, by its index in the city's
    /// street sides (`lc_sim::street_sides`).
    Street(u32),
    /// A transit station's ground, by its index in the city's stations.
    Station(u32),
    /// A lot, by parcel id.
    Lot(ParcelId),
    /// Park on open ground, by its index in
    /// [`crate::Land::open_parks`], one triangle of it (corners as a quad
    /// with its last corner repeated).
    OpenPark(u32),
}

/// What a claim is, for the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Claim {
    Street,
    Station,
    /// A school, library or clinic.
    Civic,
    /// Park, on a lot or on open ground.
    Park,
    /// A lot with a developer's building on it.
    Built,
    /// A lot nobody has built on yet.
    Empty,
}

/// Whether a new claim may have ground an old one holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// The old claim stays; the new one has to go elsewhere.
    Blocked,
    /// The new claim takes the ground: the old one is cleared or cut back.
    Takes,
}

/// The one table of who may take ground from whom.
///
/// - A street can be drawn through anything: lots are cut afresh around
///   it, and the city's parks and public buildings move onto the lots left
///   on their old ground (see [`crate::Land::relayout`]).
/// - A station takes empty lots and private buildings (the city buys
///   them), but never another station, a street's paving, a park or a
///   public building: those are the city's, and placing one tool never
///   silently removes the work of another.
/// - Park on open ground only goes where nothing else is.
/// - A lot is laid out only where no street or station stands; ground of
///   a lot is never shared with another lot.
pub fn rule(new: Claim, old: Claim) -> Rule {
    use Claim::*;
    match (new, old) {
        (Street, _) => Rule::Takes,
        (Station, Built | Empty) => Rule::Takes,
        (Station, Street | Station | Civic | Park) => Rule::Blocked,
        (Park, _) => Rule::Blocked,
        (Civic | Built | Empty, _) => Rule::Blocked,
    }
}

/// Side of the cells of the spatial index, metres.
const CELL_M: f32 = 25.0;

/// Every claim on the ground, in one spatial index.
#[derive(Clone, Debug, Default)]
pub struct Ground {
    quads: Vec<Quad>,
    holders: Vec<Holder>,
    claims: Vec<Claim>,
    cells: BTreeMap<(i32, i32), Vec<u32>>,
}

/// What stands in the way of a new claim, and what it would take.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    /// Claims that keep their ground: the new claim does not fit.
    pub blocked_by: Vec<(Holder, Claim)>,
    /// Claims the new one would clear or cut back.
    pub takes: Vec<(Holder, Claim)>,
}

impl Verdict {
    pub fn fits(&self) -> bool {
        self.blocked_by.is_empty()
    }
}

fn cells_of(q: &Quad) -> impl Iterator<Item = (i32, i32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in q {
        (x0, y0, x1, y1) = (x0.min(p[0]), y0.min(p[1]), x1.max(p[0]), y1.max(p[1]));
    }
    let c = |v: f32| (v / CELL_M).floor() as i32;
    let (cx0, cy0, cx1, cy1) = (c(x0), c(y0), c(x1), c(y1));
    (cx0..=cx1).flat_map(move |x| (cy0..=cy1).map(move |y| (x, y)))
}

impl Ground {
    pub fn new() -> Ground {
        Ground::default()
    }

    /// Records that `holder` claims `quad` as `claim`.
    pub fn add(&mut self, quad: Quad, holder: Holder, claim: Claim) {
        if !quad.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
            return;
        }
        let id = self.quads.len() as u32;
        for c in cells_of(&quad) {
            self.cells.entry(c).or_default().push(id);
        }
        self.quads.push(quad);
        self.holders.push(holder);
        self.claims.push(claim);
    }

    pub fn len(&self) -> usize {
        self.quads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.quads.is_empty()
    }

    /// Every claim whose ground overlaps `quad` by more than a sliver, in
    /// the order they were added.
    pub fn overlapping(&self, quad: &Quad) -> Vec<(Holder, Claim)> {
        self.overlapping_shapes(quad)
            .into_iter()
            .map(|(h, c, _)| (h, c))
            .collect()
    }

    /// [`Ground::overlapping`], with the ground each claim holds.
    pub fn overlapping_shapes(&self, quad: &Quad) -> Vec<(Holder, Claim, Quad)> {
        let mut ids: Vec<u32> = cells_of(quad)
            .flat_map(|c| self.cells.get(&c).into_iter().flatten().copied())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter()
            .filter(|&i| quads_overlap(quad, &self.quads[i as usize]))
            .map(|i| {
                let i = i as usize;
                (self.holders[i], self.claims[i], self.quads[i])
            })
            .collect()
    }

    /// Every claim holding the point, in the order they were added.
    pub fn at(&self, p: P) -> Vec<(Holder, Claim)> {
        let c = (
            (p[0] / CELL_M).floor() as i32,
            (p[1] / CELL_M).floor() as i32,
        );
        self.cells
            .get(&c)
            .into_iter()
            .flatten()
            .filter(|&&i| quad_contains(&self.quads[i as usize], p))
            .map(|&i| (self.holders[i as usize], self.claims[i as usize]))
            .collect()
    }

    /// What a new `claim` on `quad` would run into, by [`rule`]. Holders
    /// in `ignore` (say, the street a station stands beside) don't count.
    pub fn verdict(&self, quad: &Quad, claim: Claim, ignore: &[Holder]) -> Verdict {
        let mut v = Verdict::default();
        for (h, c) in self.overlapping(quad) {
            if ignore.contains(&h) {
                continue;
            }
            match rule(claim, c) {
                Rule::Blocked => v.blocked_by.push((h, c)),
                Rule::Takes => v.takes.push((h, c)),
            }
        }
        v
    }
}

/// Whether two convex quadrilaterals overlap by more than a sliver
/// (separating axes; touching edges do not count).
pub fn quads_overlap(a: &Quad, b: &Quad) -> bool {
    const SLIVER_M: f32 = 0.05;
    for quad in [a, b] {
        for i in 0..4 {
            let (p, q) = (quad[i], quad[(i + 1) % 4]);
            let len = (q[0] - p[0]).hypot(q[1] - p[1]);
            if len < 1e-6 {
                continue;
            }
            let n = [-(q[1] - p[1]) / len, (q[0] - p[0]) / len];
            let span = |c: &Quad| {
                c.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| {
                    let d = v[0] * n[0] + v[1] * n[1];
                    (lo.min(d), hi.max(d))
                })
            };
            let (a0, a1) = span(a);
            let (b0, b1) = span(b);
            if a1 - b0 <= SLIVER_M || b1 - a0 <= SLIVER_M {
                return false;
            }
        }
    }
    true
}

/// Whether the point lies in the convex quadrilateral (either winding).
pub fn quad_contains(q: &Quad, p: P) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let cross = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if cross.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// The band `half` metres either side of the segment from `p` to `q`.
pub fn band(p: P, q: P, half: f32) -> Quad {
    let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
    let len = dx.hypot(dy).max(1e-6);
    let (nx, ny) = (-dy / len * half, dx / len * half);
    [
        [p[0] + nx, p[1] + ny],
        [q[0] + nx, q[1] + ny],
        [q[0] - nx, q[1] - ny],
        [p[0] - nx, p[1] - ny],
    ]
}

/// An axis-aligned square of side `side` with its low corner at `at`.
pub fn square(at: P, side: f32) -> Quad {
    [
        at,
        [at[0] + side, at[1]],
        [at[0] + side, at[1] + side],
        [at[0], at[1] + side],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::rng::Rng;

    fn random_quad(rng: &mut Rng) -> Quad {
        let c = [
            (rng.unit_f64() as f32) * 300.0,
            (rng.unit_f64() as f32) * 300.0,
        ];
        let (w, d) = (
            2.0 + (rng.unit_f64() as f32) * 60.0,
            2.0 + (rng.unit_f64() as f32) * 40.0,
        );
        let a = (rng.unit_f64() as f32) * std::f32::consts::TAU;
        let (u, v) = ([a.cos(), a.sin()], [-a.sin(), a.cos()]);
        let at = |s: f32, t: f32| [c[0] + u[0] * s + v[0] * t, c[1] + u[1] * s + v[1] * t];
        [at(0.0, 0.0), at(w, 0.0), at(w, d), at(0.0, d)]
    }

    #[test]
    fn the_index_finds_what_a_full_scan_finds() {
        // Oracle: the spatial index against checking every claim.
        let mut rng = Rng::new(11);
        let mut ground = Ground::new();
        let mut all = Vec::new();
        for i in 0..400 {
            let q = random_quad(&mut rng);
            ground.add(q, Holder::Lot(i), Claim::Empty);
            all.push(q);
        }
        for _ in 0..300 {
            let probe = random_quad(&mut rng);
            let found: Vec<Holder> = ground
                .overlapping(&probe)
                .into_iter()
                .map(|h| h.0)
                .collect();
            let scan: Vec<Holder> = (0..all.len())
                .filter(|&i| quads_overlap(&probe, &all[i]))
                .map(|i| Holder::Lot(i as u32))
                .collect();
            assert_eq!(found, scan);
            let p = [
                (rng.unit_f64() as f32) * 300.0,
                (rng.unit_f64() as f32) * 300.0,
            ];
            let here: Vec<Holder> = ground.at(p).into_iter().map(|h| h.0).collect();
            let scan: Vec<Holder> = (0..all.len())
                .filter(|&i| quad_contains(&all[i], p))
                .map(|i| Holder::Lot(i as u32))
                .collect();
            assert_eq!(here, scan);
        }
    }

    #[test]
    fn quads_overlap_matches_a_point_grid() {
        let mut rng = Rng::new(7);
        for _ in 0..300 {
            let (a, b) = (random_quad(&mut rng), random_quad(&mut rng));
            // A point well inside both proves an overlap.
            let mut shared = false;
            for i in 0..60 {
                for j in 0..60 {
                    let p = [i as f32 * 5.0, j as f32 * 5.0];
                    shared |= quad_contains(&a, p) && quad_contains(&b, p);
                }
            }
            if shared {
                assert!(quads_overlap(&a, &b), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn the_city_keeps_its_own_ground() {
        use Claim::*;
        // Nothing but a street may take a park or a public building.
        for new in [Station, Park, Civic, Built, Empty] {
            assert_eq!(rule(new, Park), Rule::Blocked);
            assert_eq!(rule(new, Civic), Rule::Blocked);
            assert_eq!(rule(new, Station), Rule::Blocked);
        }
        assert_eq!(rule(Street, Park), Rule::Takes);
        // A station buys out private land.
        assert_eq!(rule(Station, Built), Rule::Takes);
        assert_eq!(rule(Station, Empty), Rule::Takes);
    }

    #[test]
    fn a_verdict_ignores_what_it_is_told_to() {
        let mut g = Ground::new();
        g.add(
            band([0.0, 0.0], [100.0, 0.0], 6.5),
            Holder::Street(0),
            Claim::Street,
        );
        g.add(square([10.0, 10.0], 20.0), Holder::Lot(0), Claim::Park);
        g.add(square([40.0, 10.0], 20.0), Holder::Lot(1), Claim::Built);
        let fp = [[5.0, 2.0], [70.0, 2.0], [70.0, 20.0], [5.0, 20.0]];
        let v = g.verdict(&fp, Claim::Station, &[Holder::Street(0)]);
        assert_eq!(v.blocked_by, vec![(Holder::Lot(0), Claim::Park)]);
        assert_eq!(v.takes, vec![(Holder::Lot(1), Claim::Built)]);
        assert!(!v.fits());
    }
}
