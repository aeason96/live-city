//! A ready-made town laid out to fit the land: the "Demo town" of the
//! viewer, on generated terrain.
//!
//! The plan borrows the way real towns grew rather than copying any one
//! of them. Around the flattest, driest spot near the middle of the map:
//!
//! - an **old town**: a market square round a built-up block in the
//!   middle, straight streets out through the gates and gently curving
//!   lanes between them, a lane circling halfway out, and narrow alleys
//!   (yokocho, medieval lanes) cutting the outer blocks;
//! - a **ring boulevard** where the old walls stood, an avenue all round
//!   the old town;
//! - **radial boulevards** running from the old town's gates out to the
//!   edge of town, crossing an **outer ring** avenue at **roundabouts**;
//! - between the boulevards, **districts** each laid out as its own grid at
//!   its own angle and block size: aligned with a boulevard, running out
//!   from the centre, or (on a hillside) along the contours so its streets
//!   stay gentle; one district near the centre has an alley down the middle
//!   of every block;
//! - a car-free **promenade** along any river, lake or sea front in town.
//!
//! A street is laid only where the land allows: not on slopes steeper than
//! [`MAX_STREET_GRADE`], not through water. Avenues bridge water up to
//! [`MAX_BRIDGE_M`]; other streets stop at the shore. Streets cut off from
//! the main town are left out. Trams run out along the boulevards and
//! round the old town's ring, buses round the outer ring and across town,
//! each from a station at its first stop. Junctions where an avenue meets
//! another street get traffic signals, except at roundabouts. Everything
//! follows from the seed, so the same seed and land always give the same
//! town.

use crate::{City, LineSpec, StreetKind, Terrain};
use lc_network::rng::Rng;
use lc_network::terrain::Landform;
use lc_network::NodeId;
use lc_transit::Vehicle;
use std::f32::consts::{PI, TAU};

/// Steepest street the town builds, rise over run.
pub const MAX_STREET_GRADE: f32 = 0.12;
/// Longest stretch of water an avenue bridges, metres.
pub const MAX_BRIDGE_M: f32 = 300.0;
/// Radius of a roundabout's ring road, metres.
pub const ROUNDABOUT_M: f32 = 24.0;
/// Export jobs the demo town starts with.
const BASE_JOBS: u32 = 3_000;
/// How far inside a district's edge its own streets stop, metres: close
/// enough that their ends join the boulevard or ring alongside.
const DISTRICT_MARGIN_M: f32 = 9.0;
/// A promenade runs this far inland from the water's edge, metres.
const PROMENADE_M: f32 = 24.0;

type P = [f32; 2];

/// A demo town on generated land of `form` covering `[0, size_m]²` (the
/// land reaches `margin_m` beyond it on every side).
pub fn demo_town(seed: u64, form: Landform, size_m: f32, margin_m: f32) -> City {
    let terrain = Terrain::generate(
        seed,
        form,
        [-margin_m, -margin_m],
        size_m + 2.0 * margin_m,
        25.0,
    );
    town_on(seed, terrain, size_m)
}

/// How a town is laid out, beyond what the seed picks: the knobs the
/// showcase cities turn. [`TownStyle::default`] is the viewer's Demo town.
#[derive(Clone, Debug, PartialEq)]
pub struct TownStyle {
    /// The town's overall plan.
    pub pattern: Pattern,
    /// How many radial boulevards (diagonals, for [`Pattern::Grand`]);
    /// `None` lets the seed pick 5 to 7.
    pub spokes: Option<usize>,
    /// How far the town reaches on average, metres.
    pub reach_m: f32,
    /// Put the centre by the water (a harbour or lakeside town) rather
    /// than as far from it as the land allows.
    pub shore: bool,
    /// Two metro lines under the boulevards, crossing beneath the centre.
    pub metro: bool,
}

/// A town's overall plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// An old town inside a ring boulevard, radial boulevards and
    /// districts between them.
    Radial,
    /// One grand grid of square blocks round a central place, with diagonal
    /// boulevards cutting across it and a tree-lined car-free promenade
    /// down the middle.
    Grand,
    /// A grid of superblocks: avenues lined with towers round each one, a
    /// lane running round inside them, and a mesh of narrow lanes in the
    /// middle, like the old lane quarters left standing between the towers
    /// of a fast-grown city.
    Superblocks,
}

impl Default for TownStyle {
    fn default() -> Self {
        TownStyle {
            pattern: Pattern::Radial,
            spokes: None,
            reach_m: 1_400.0,
            shore: false,
            metro: false,
        }
    }
}

/// Where a demo town's parts go: its centre, the rings and the radial
/// boulevards. Distances are from the centre; directions are radians
/// anticlockwise from east.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub centre: P,
    /// Half the width of the old town's market square, metres.
    pub square_m: f32,
    /// Mean radius of the ring boulevard round the old town, metres.
    pub old_town_m: f32,
    /// How far the town reaches on average, metres.
    pub reach_m: f32,
    /// Directions of the radial boulevards, ascending.
    pub spokes: Vec<f32>,
    old_phase: [f32; 2],
    edge_phase: [f32; 3],
    /// How far the rings and edge wander from round: 1 for an old town,
    /// 0 for a planned grand plan.
    wobble: f32,
}

impl Plan {
    /// Lays out the plan of the town for `seed` on `terrain` within
    /// `[0, size_m]²`.
    pub fn new(seed: u64, terrain: &Terrain, size_m: f32) -> Plan {
        Plan::styled(seed, terrain, size_m, &TownStyle::default())
    }

    /// The plan of a town laid out in `style`.
    pub fn styled(seed: u64, terrain: &Terrain, size_m: f32, style: &TownStyle) -> Plan {
        let mut rng = Rng::new(seed ^ 0xD3E0_7041_5EED_C17E);
        let centre = find_centre(terrain, size_m, style.shore, &mut rng);
        let mut u = || rng.unit_f64() as f32;
        let square_m = 45.0 + 15.0 * u();
        let old_town_m = 260.0 + 80.0 * u();
        let old_phase = [u() * TAU, u() * TAU];
        let edge_phase = [u() * TAU, u() * TAU, u() * TAU];
        let n = 5 + (u() * 3.0) as usize;
        let n = style.spokes.unwrap_or(n);
        let gap = TAU / n as f32;
        let turn = u() * TAU;
        let grand = style.pattern == Pattern::Grand;
        let spokes = (0..n)
            .map(|k| {
                let jitter = if grand { 0.0 } else { (u() - 0.5) * 0.4 * gap };
                turn + k as f32 * gap + jitter
            })
            .collect();
        Plan {
            centre,
            square_m,
            // A square place at the heart of a grand plan, 180 m across.
            old_town_m: if grand { 90.0 } else { old_town_m },
            reach_m: style.reach_m,
            spokes,
            old_phase,
            edge_phase,
            wobble: if grand { 0.0 } else { 1.0 },
        }
    }

    /// The point `r` metres from the centre in direction `phi`.
    pub fn at(&self, phi: f32, r: f32) -> P {
        [
            self.centre[0] + r * phi.cos(),
            self.centre[1] + r * phi.sin(),
        ]
    }

    /// Distance and direction of `p` from the centre.
    pub fn polar(&self, p: P) -> (f32, f32) {
        let (dx, dy) = (p[0] - self.centre[0], p[1] - self.centre[1]);
        (dx.hypot(dy), dy.atan2(dx))
    }

    /// Radius of the old town's ring boulevard in direction `phi`: the
    /// line of the old walls, not quite round. In a grand plan, the square
    /// place at its heart, its corners on the diagonals.
    pub fn old_ring_m(&self, phi: f32) -> f32 {
        if self.wobble == 0.0 {
            let d = phi - self.spokes[0] - PI / 4.0;
            return self.old_town_m / d.cos().abs().max(d.sin().abs());
        }
        let [a, b] = self.old_phase;
        self.old_town_m
            * (1.0 + self.wobble * (0.05 * (2.0 * phi + a).sin() + 0.03 * (3.0 * phi + b).sin()))
    }

    /// How far the town reaches in direction `phi`: its edge wanders.
    pub fn edge_m(&self, phi: f32) -> f32 {
        let [a, b, c] = self.edge_phase;
        self.reach_m
            * (0.85
                + 0.12 * (2.0 * phi + a).sin()
                + 0.07 * (3.0 * phi + b).sin()
                + 0.04 * (5.0 * phi + c).sin())
    }

    /// Radius of the outer ring avenue in direction `phi`: about 60% of
    /// the way out, following the shape of the town.
    pub fn outer_ring_m(&self, phi: f32) -> f32 {
        (0.6 * self.edge_m(phi)).max(1.8 * self.old_town_m)
    }
}

/// Wraps an angle difference into `[0, TAU)`.
fn wrap(a: f32) -> f32 {
    a.rem_euclid(TAU)
}

fn dist(p: P, q: P) -> f32 {
    (q[0] - p[0]).hypot(q[1] - p[1])
}

/// A road to lay, as a polyline, before the land has had its say.
struct Road {
    points: Vec<P>,
    closed: bool,
    kind: StreetKind,
}

/// The roads of a town, as the land allows them.
struct Layout<'a> {
    terrain: &'a Terrain,
    size_m: f32,
    roads: Vec<Road>,
}

impl Layout<'_> {
    fn inside(&self, p: P) -> bool {
        p.iter()
            .all(|&c| (150.0..=self.size_m - 150.0).contains(&c))
    }

    /// Adds the stretches of the polyline `points` (a ring if `closed`)
    /// that the land allows: every piece between consecutive points must
    /// be gentle enough and dry, except that an avenue bridges up to
    /// [`MAX_BRIDGE_M`] of water between two dry stretches.
    fn add(&mut self, points: &[P], closed: bool, kind: StreetKind) {
        let mut pts = points.to_vec();
        if closed {
            pts.push(pts[0]);
        }
        if pts.len() < 2 {
            return;
        }
        let pieces = pts.len() - 1;
        let t = self.terrain;
        let ok: Vec<bool> = (0..pieces)
            .map(|j| {
                let (p, q) = (pts[j], pts[j + 1]);
                self.inside(p) && self.inside(q) && fits(t, p, q)
            })
            .collect();
        let wet: Vec<bool> = (0..pieces)
            .map(|j| crosses_water(t, pts[j], pts[j + 1]))
            .collect();
        let mut usable: Vec<bool> = ok.iter().zip(&wet).map(|(&o, &w)| o && !w).collect();
        if kind == StreetKind::Avenue {
            let mut j = 0;
            while j < pieces {
                if !wet[j] {
                    j += 1;
                    continue;
                }
                let start = j;
                while j < pieces && wet[j] {
                    j += 1;
                }
                let span: f32 = (start..j).map(|k| dist(pts[k], pts[k + 1])).sum();
                let landed = start > 0 && j < pieces && usable[start - 1] && usable[j];
                if landed && span <= MAX_BRIDGE_M && ok[start..j].iter().all(|&o| o) {
                    usable[start..j].iter_mut().for_each(|x| *x = true);
                }
            }
        }
        if closed && usable.iter().all(|&u| u) {
            // A ring repeats its first point at the end, as
            // `StreetMap::draw_path` expects.
            let ring = simplify(&pts);
            if ring.len() >= 4 {
                self.roads.push(Road {
                    points: ring,
                    closed: true,
                    kind,
                });
            }
            return;
        }
        // A broken ring starts at a gap, so no stretch is cut in two.
        let first = if closed {
            usable.iter().position(|&u| !u).unwrap_or(0)
        } else {
            0
        };
        let order: Vec<usize> = (0..pieces).map(|k| (first + k) % pieces).collect();
        let mut run: Vec<P> = Vec::new();
        for (k, &j) in order.iter().enumerate() {
            if usable[j] {
                if run.is_empty() {
                    run.push(pts[j]);
                }
                run.push(pts[j + 1]);
            }
            if !usable[j] || k + 1 == order.len() {
                if run.len() >= 2 {
                    self.roads.push(Road {
                        points: simplify(&run),
                        closed: false,
                        kind,
                    });
                }
                run.clear();
            }
        }
    }
}

/// Drops points where a polyline runs on straight (turning under half a
/// degree), so a straight street is drawn as one road, not many.
fn simplify(pts: &[P]) -> Vec<P> {
    let mut out: Vec<P> = Vec::with_capacity(pts.len());
    for (k, &p) in pts.iter().enumerate() {
        if k == 0 || k + 1 == pts.len() {
            out.push(p);
            continue;
        }
        let a = out[out.len() - 1];
        let q = pts[k + 1];
        let (d1, d2) = ([p[0] - a[0], p[1] - a[1]], [q[0] - p[0], q[1] - p[1]]);
        let cross = d1[0] * d2[1] - d1[1] * d2[0];
        let dot = d1[0] * d2[0] + d1[1] * d2[1];
        if cross.atan2(dot).abs() > 0.5f32.to_radians() {
            out.push(p);
        }
    }
    out.dedup_by(|a, b| dist(*a, *b) < 0.5);
    out
}

/// Points along the arc at radius `r(phi)` from direction `from` to `to`
/// (radians, `to` > `from`), about `step_m` apart, ends included.
fn arc(plan: &Plan, from: f32, to: f32, r: impl Fn(f32) -> f32, step_m: f32) -> Vec<P> {
    let mid = r(0.5 * (from + to));
    let n = ((to - from) * mid / step_m).ceil().max(1.0) as usize;
    (0..=n)
        .map(|k| {
            let phi = from + (to - from) * k as f32 / n as f32;
            plan.at(phi, r(phi))
        })
        .collect()
}

/// Points along the straight line from `p` to `q`, about `step_m` apart.
fn line(p: P, q: P, step_m: f32) -> Vec<P> {
    let n = (dist(p, q) / step_m).ceil().max(1.0) as usize;
    (0..=n)
        .map(|k| {
            let f = k as f32 / n as f32;
            [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f]
        })
        .collect()
}

/// A lane of the old town: its points from the square out to the ring.
struct Lane {
    points: Vec<P>,
}

impl Lane {
    /// The point on the lane `r` metres from the centre, between its
    /// points (lanes run steadily outward).
    fn at_radius(&self, plan: &Plan, r: f32) -> Option<P> {
        self.points.windows(2).find_map(|w| {
            let (ra, rb) = (plan.polar(w[0]).0, plan.polar(w[1]).0);
            (ra <= r && r <= rb && rb > ra).then(|| {
                let f = (r - ra) / (rb - ra);
                [
                    w[0][0] + (w[1][0] - w[0][0]) * f,
                    w[0][1] + (w[1][1] - w[0][1]) * f,
                ]
            })
        })
    }
}

/// A town laid out on `terrain`, within `[0, size_m]²`.
pub fn town_on(seed: u64, terrain: Terrain, size_m: f32) -> City {
    town_styled(seed, terrain, size_m, &TownStyle::default())
}

/// A town laid out in `style` on `terrain`, within `[0, size_m]²`.
pub fn town_styled(seed: u64, terrain: Terrain, size_m: f32, style: &TownStyle) -> City {
    if style.pattern == Pattern::Superblocks {
        return superblock_town(seed, terrain, size_m, style);
    }
    let plan = Plan::styled(seed, &terrain, size_m, style);
    let grand = style.pattern == Pattern::Grand;
    let mut rng = Rng::new(seed ^ 0x0A1D_70E1_57AE_E75A);
    let mut lay = Layout {
        terrain: &terrain,
        size_m,
        roads: Vec::new(),
    };
    let n = plan.spokes.len();
    let spoke = |k: usize| plan.spokes[k % n] + if k >= n { TAU } else { 0.0 };

    // The ring boulevard where the walls stood; in a grand plan, the
    // avenues round its central place.
    if grand {
        let corners: Vec<P> = (0..4)
            .map(|k| {
                let phi = plan.spokes[0] + k as f32 * PI / 2.0;
                plan.at(phi, plan.old_ring_m(phi))
            })
            .collect();
        lay.add(&corners, true, StreetKind::Avenue);
    } else {
        let walls = arc(&plan, 0.0, TAU, |phi| plan.old_ring_m(phi), 30.0);
        lay.add(&walls[..walls.len() - 1], true, StreetKind::Avenue);
    }

    if !grand {
        // The old town's market square: four straight streets round a block
        // built up like the market hall or town hall block of an old town
        // (straight sides leave room for lots, a curve would not).
        let facing = plan.spokes[0];
        let square: Vec<P> = (0..4)
            .map(|k| {
                plan.at(
                    facing + PI / 4.0 + k as f32 * PI / 2.0,
                    plan.square_m * 2f32.sqrt(),
                )
            })
            .collect();
        lay.add(&square, true, StreetKind::Local);
        // Where a street leaving the centre in direction `dir` meets the square.
        let square_edge = |dir: f32| {
            let d = dir - facing;
            plan.square_m / d.cos().abs().max(d.sin().abs())
        };

        // Lanes from the market square to the ring: one through each gate
        // (where a boulevard leaves) and more between wide-apart gates.
        let mut lane_dirs: Vec<(f32, bool)> = Vec::new();
        for k in 0..n {
            let (a, b) = (spoke(k), spoke(k + 1));
            lane_dirs.push((a, true));
            let gap = b - a;
            let extra = (gap / 0.75) as usize;
            for e in 1..=extra {
                let f = e as f32 / (extra + 1) as f32 + 0.1 * (rng.unit_f64() as f32 - 0.5);
                lane_dirs.push((a + gap * f, false));
            }
        }
        let mut lanes: Vec<Lane> = Vec::new();
        for &(dir, gate) in &lane_dirs {
            // Through a gate the street runs dead straight on into its
            // boulevard; between gates a lane sweeps in one gentle curve.
            let (r0, r1) = (square_edge(dir), plan.old_ring_m(dir));
            let sweep = if gate {
                0.0
            } else {
                let s = 12.0 + 10.0 * rng.unit_f64() as f32;
                if rng.below(2) == 0 {
                    s
                } else {
                    -s
                }
            };
            let steps = ((r1 - r0) / 15.0).ceil().max(2.0) as usize;
            let points: Vec<P> = (0..=steps)
                .map(|k| {
                    let f = k as f32 / steps as f32;
                    let r = r0 + (r1 - r0) * f;
                    let phi = dir + sweep * (f * PI).sin() / r;
                    plan.at(phi, if k == steps { plan.old_ring_m(phi) } else { r })
                })
                .collect();
            lay.add(&points, false, StreetKind::Local);
            lanes.push(Lane { points });
        }

        // A lane circling halfway out, and alleys across the blocks between
        // lanes: a clean arc round the outer band, and one out to the ring
        // where the blocks are wide.
        let mid_m = 0.55 * plan.old_town_m;
        let wob = rng.unit_f64() as f32 * TAU;
        let mid_r = |phi: f32| mid_m * (1.0 + 0.06 * (3.0 * phi + wob).sin());
        let mid = arc(&plan, 0.0, TAU, mid_r, 25.0);
        lay.add(&mid[..mid.len() - 1], true, StreetKind::Local);
        for k in 0..lanes.len() {
            let (a, b) = (&lanes[k], &lanes[(k + 1) % lanes.len()]);
            // Alleys only in the outer band: the inner blocks are small.
            let r = 0.5 * (mid_m * 1.06 + plan.old_town_m * 0.95);
            if let (Some(p), Some(q)) = (a.at_radius(&plan, r), b.at_radius(&plan, r)) {
                let (pa, pb) = (plan.polar(p).1, plan.polar(q).1);
                let span = wrap(pb - pa);
                let mut points = arc(&plan, pa, pa + span, |_| r, 20.0);
                let last = points.len() - 1;
                (points[0], points[last]) = (p, q);
                lay.add(&points, false, StreetKind::Alley);
            }
            let (pa, pb) = (
                plan.polar(a.points[a.points.len() - 1]).1,
                plan.polar(b.points[b.points.len() - 1]).1,
            );
            let span = wrap(pb - pa);
            if span * mid_m > 110.0 {
                let phi = pa + 0.5 * span;
                let points = line(
                    plan.at(phi, mid_r(phi)),
                    plan.at(phi, plan.old_ring_m(phi)),
                    30.0,
                );
                lay.add(&points, false, StreetKind::Alley);
            }
        }
    }

    // Radial boulevards from the gates to the edge of town, each crossing
    // the outer ring at a roundabout where the ground there allows one.
    let mut roundabouts: Vec<P> = Vec::new();
    let mut cut = vec![0.0f32; n];
    for (k, cut) in cut.iter_mut().enumerate() {
        let dir = spoke(k);
        let ring = plan.outer_ring_m(dir);
        let o = plan.at(dir, ring);
        let disc: Vec<P> = (0..20)
            .map(|j| {
                let a = j as f32 * TAU / 20.0;
                [o[0] + ROUNDABOUT_M * a.cos(), o[1] + ROUNDABOUT_M * a.sin()]
            })
            .collect();
        let dry_and_level = lay.inside(o)
            && (0..disc.len()).all(|j| {
                let (p, q) = (disc[j], disc[(j + 1) % disc.len()]);
                fits(&terrain, p, q) && !crosses_water(&terrain, p, q) && fits(&terrain, o, p)
            });
        let from = plan.at(dir, plan.old_ring_m(dir));
        let to = plan.at(dir, plan.edge_m(dir));
        if dry_and_level {
            roundabouts.push(o);
            *cut = ROUNDABOUT_M / ring;
            lay.add(&disc, true, StreetKind::Avenue);
            lay.add(
                &line(from, plan.at(dir, ring - ROUNDABOUT_M), 50.0),
                false,
                StreetKind::Avenue,
            );
            lay.add(
                &line(plan.at(dir, ring + ROUNDABOUT_M), to, 50.0),
                false,
                StreetKind::Avenue,
            );
        } else {
            lay.add(&line(from, to, 50.0), false, StreetKind::Avenue);
        }
    }
    // The outer ring, from roundabout to roundabout.
    for k in 0..n {
        let (a, b) = (spoke(k) + cut[k], spoke(k + 1) - cut[(k + 1) % n]);
        let points = arc(&plan, a, b, |phi| plan.outer_ring_m(phi), 30.0);
        lay.add(&points, false, StreetKind::Avenue);
    }

    if grand {
        grand_grid(&mut lay, &plan, &mut rng, &roundabouts);
    } else {
        // Districts between the boulevards, inside and outside the outer
        // ring, each its own grid. One district by the old town has an alley
        // down the middle of every block.
        let alley_district = rng.below(n as u64) as usize;
        for k in 0..n {
            let (a, b) = (spoke(k), spoke(k + 1));
            for outer in [false, true] {
                district(
                    &mut lay,
                    &plan,
                    &mut rng,
                    a,
                    b,
                    outer,
                    !outer && k == alley_district,
                );
            }
        }
    }

    promenades(&mut lay, &plan);

    let mut city = lay_streets(seed, &terrain, lay.roads, &roundabouts);
    transit(&mut city, &plan, style.metro);
    // The ready-made town is the starting point: nothing to undo.
    city.history.clear();
    city
}

/// Draws `roads` as the town's street map on `terrain`, leaving out any
/// street the land does not allow, and switches off the signals round
/// the `roundabouts` (centres).
fn lay_streets(seed: u64, terrain: &Terrain, roads: Vec<Road>, roundabouts: &[P]) -> City {
    // Lay the streets.
    let mut city = City::blank(seed, BASE_JOBS);
    city.set_terrain(Some(terrain.clone()));
    let mut map = city.street_map.take().expect("a blank city has a map");
    let roads: Vec<(Vec<P>, bool, StreetKind)> = roads
        .into_iter()
        .map(|r| (r.points, r.closed, r.kind))
        .collect();
    map.draw_paths(&roads);
    // An end snapped to a nearby junction can pull a street over the
    // water's edge (only avenues bridge) or up a slope a little steeper
    // than the town builds: such a street is left out.
    let nodes = map.nodes.clone();
    map.streets.retain(|s| {
        let (p, q) = (nodes[s.a as usize], nodes[s.b as usize]);
        if crosses_water(terrain, p, q) {
            return s.kind == StreetKind::Avenue;
        }
        let rise = (terrain.ground_at(q) - terrain.ground_at(p)).abs();
        rise <= MAX_STREET_GRADE * dist(p, q).max(1.0) + 0.05
    });
    keep_largest_component(&mut map);
    prune_dead_ends(&mut map, 3);
    city.street_map = Some(map);
    city.rebuild_network();

    // Roundabouts keep traffic moving without signals.
    let map = city.street_map.as_ref().expect("just laid");
    let mut on_ring: Vec<u32> = Vec::new();
    for s in &map.streets {
        for node in [s.a, s.b] {
            let p = map.nodes[node as usize];
            if roundabouts
                .iter()
                .any(|&o| (dist(o, p) - ROUNDABOUT_M).abs() < 1.5)
            {
                on_ring.push(node);
            }
        }
    }
    on_ring.sort_unstable();
    on_ring.dedup();
    for node in on_ring {
        city.signal_overrides.insert(node, false);
    }

    city
}

/// Side of a superblock, between the centre lines of its avenues, metres.
const SUPERBLOCK_M: f32 = 300.0;

/// A town of [`Pattern::Superblocks`]: a square grid of avenues
/// [`SUPERBLOCK_M`] apart, as far as `style.reach_m` either way from the
/// centre, with a local street through the middle of each superblock both
/// ways. Every block between them is lined with streets for towers, and
/// lanes thread through its middle: one across, and one from each side
/// meeting it at T-junctions, so between the towers runs a maze of lanes
/// for small shops. Metro lines run under the two avenues through the
/// centre, trams and buses along avenues further out.
fn superblock_town(seed: u64, terrain: Terrain, size_m: f32, style: &TownStyle) -> City {
    let plan = Plan::styled(seed, &terrain, size_m, style);
    let mut rng = Rng::new(seed ^ 0x5B10_C4ED_1A4E_5EED);
    let mut lay = Layout {
        terrain: &terrain,
        size_m,
        roads: Vec::new(),
    };
    // Lined up with the land's first boulevard direction, so the seed
    // turns the grid.
    let angle = plan.spokes[0];
    let (u, v) = ([angle.cos(), angle.sin()], [-angle.sin(), angle.cos()]);
    let n = ((style.reach_m / SUPERBLOCK_M).round() as i32).max(1);
    let half = n as f32 * SUPERBLOCK_M;
    let at = |a: f32, b: f32| -> P {
        [
            plan.centre[0] + u[0] * a + v[0] * b,
            plan.centre[1] + u[1] * a + v[1] * b,
        ]
    };
    // The avenues, edge to edge.
    for i in -n..=n {
        let o = i as f32 * SUPERBLOCK_M;
        lay.add(
            &line(at(-half, o), at(half, o), 50.0),
            false,
            StreetKind::Avenue,
        );
        lay.add(
            &line(at(o, -half), at(o, half), 50.0),
            false,
            StreetKind::Avenue,
        );
    }
    // A local street down the middle of each superblock both ways, so
    // it is four blocks, each with streets on all four sides for towers.
    for i in -n..n {
        let o = (i as f32 + 0.5) * SUPERBLOCK_M;
        lay.add(
            &line(at(-half, o), at(half, o), 50.0),
            false,
            StreetKind::Local,
        );
        lay.add(
            &line(at(o, -half), at(o, half), 50.0),
            false,
            StreetKind::Local,
        );
    }
    // Lanes through each block, in its own frame: (a, b) from its corner,
    // a along u. One lane crosses it one way, a little off the middle;
    // on either side of it a lane crosses the other way, the two never
    // in line, so they meet it at T-junctions like old lane quarters.
    let side = SUPERBLOCK_M / 2.0;
    let jitter = |rng: &mut Rng, lo: f32, hi: f32| lo + (hi - lo) * rng.unit_f64() as f32;
    for i in -2 * n..2 * n {
        for j in -2 * n..2 * n {
            let (a0, b0) = (i as f32 * side, j as f32 * side);
            let p = |a: f32, b: f32| at(a0 + a, b0 + b);
            // Alternate blocks turn the pattern a quarter, so the lanes
            // do not run on in line from block to block.
            let turn = (i + j).rem_euclid(2) == 1;
            let q = |a: f32, b: f32| if turn { p(b, a) } else { p(a, b) };
            let mid = jitter(&mut rng, 0.4, 0.6) * side;
            lay.add(
                &line(q(0.0, mid), q(side, mid), 25.0),
                false,
                StreetKind::Alley,
            );
            let lo = jitter(&mut rng, 0.3, 0.45) * side;
            let hi = jitter(&mut rng, 0.55, 0.7) * side;
            lay.add(
                &line(q(lo, 0.0), q(lo, mid), 25.0),
                false,
                StreetKind::Alley,
            );
            lay.add(
                &line(q(hi, mid), q(hi, side), 25.0),
                false,
                StreetKind::Alley,
            );
        }
    }
    let mut city = lay_streets(seed, &terrain, lay.roads, &[]);

    // Metro under the two avenues through the centre, a stop at every
    // other junction; trams along avenues further out, a stop at each.
    let along = |o: f32, first: bool, every: i32| -> Vec<P> {
        (-n..=n)
            .filter(|k| k.rem_euclid(every) == 0)
            .map(|k| {
                let t = k as f32 * SUPERBLOCK_M;
                if first {
                    at(t, o)
                } else {
                    at(o, t)
                }
            })
            .collect()
    };
    let far = ((n + 1) / 2) as f32 * SUPERBLOCK_M;
    let mut lines = vec![
        ("Tram 1", Vehicle::Tram, along(far, true, 1), 6u32),
        ("Tram 2", Vehicle::Tram, along(-far, false, 1), 6),
        ("Bus 3", Vehicle::Bus, along(-far, true, 1), 8),
        ("Bus 4", Vehicle::Bus, along(far, false, 1), 8),
    ];
    if style.metro {
        lines.push(("Metro A", Vehicle::Metro, along(0.0, true, 2), 4));
        lines.push(("Metro B", Vehicle::Metro, along(0.0, false, 2), 4));
    }
    for (name, vehicle, waypoints, headway_min) in lines {
        let stops = good_stretch(&city, vehicle, &waypoints);
        if stops.len() >= 3 {
            city.place_station(stops[0], vehicle);
            city.add_line(LineSpec {
                name: name.into(),
                vehicle,
                stops,
                headway_min,
            });
        }
    }
    city.history.clear();
    city
}

/// The grand plan's grid: square blocks over the whole town, lined up so
/// the diagonal boulevards run corner to corner through its junctions.
/// Every fourth street is an avenue; the street down the middle one way
/// is a car-free promenade with trees. The grid stops short of the central place,
/// the edge of town and the roundabouts.
fn grand_grid(lay: &mut Layout, plan: &Plan, rng: &mut Rng, roundabouts: &[P]) {
    let block = 110.0 + 25.0 * rng.unit_f64() as f32;
    let angle = plan.spokes[0] + PI / 4.0;
    let (u, v) = ([angle.cos(), angle.sin()], [-angle.sin(), angle.cos()]);
    let m = DISTRICT_MARGIN_M;
    let within = |p: P| {
        let (r, phi) = plan.polar(p);
        r >= plan.old_ring_m(phi) + m
            && r <= plan.edge_m(phi)
            && roundabouts.iter().all(|&o| dist(o, p) > ROUNDABOUT_M + 2.0)
    };
    let reach = plan.reach_m * 1.3;
    let lines = (reach / block).ceil() as i32;
    let step = 4.0;
    for family in 0..2 {
        let (dir, across) = if family == 0 { (u, v) } else { (v, u) };
        for i in -lines..=lines {
            let kind = if i == 0 && family == 1 {
                StreetKind::CarFree
            } else if i % 4 == 0 {
                StreetKind::Avenue
            } else {
                StreetKind::Local
            };
            let o = i as f32 * block;
            let samples = (2.0 * reach / step) as i32;
            let mut run: Vec<P> = Vec::new();
            for k in 0..=samples {
                let s = -reach + k as f32 * step;
                let p = [
                    plan.centre[0] + across[0] * o + dir[0] * s,
                    plan.centre[1] + across[1] * o + dir[1] * s,
                ];
                let inside = within(p);
                if inside {
                    run.push(p);
                }
                if !inside || k == samples {
                    if run.len() >= 2 && dist(run[0], run[run.len() - 1]) >= 30.0 {
                        lay.add(&resample(&run, 0.5 * block), false, kind);
                    }
                    run.clear();
                }
            }
        }
    }
}

/// How a district's streets are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    /// A straight grid at the angle given.
    Grid(f32),
    /// A grid whose streets one way sway gently from side to side: a
    /// garden suburb.
    Wavy(f32),
    /// Streets round the centre in arcs, with radial streets across them:
    /// a canal-belt plan.
    Belts,
}

/// Lays out one district: the land between boulevards `a` and `b`
/// (directions, `b` > `a`), inside the outer ring or (`outer`) beyond it.
/// On a hillside the streets run along the contours (steep cross streets
/// fall away where the land is too steep); on level ground the district
/// picks a grid lined up with a boulevard or running out from the centre,
/// arcs round the centre, or (further out) gently curving streets. With
/// `alleys`, an alley runs down the middle of every block.
fn district(
    lay: &mut Layout,
    plan: &Plan,
    rng: &mut Rng,
    a: f32,
    b: f32,
    outer: bool,
    alleys: bool,
) {
    let width = b - a;
    let r_in = |phi: f32| {
        if outer {
            plan.outer_ring_m(phi)
        } else {
            plan.old_ring_m(phi)
        }
    };
    let r_out = |phi: f32| {
        if outer {
            plan.edge_m(phi)
        } else {
            plan.outer_ring_m(phi)
        }
    };
    let m = DISTRICT_MARGIN_M;
    let within = |p: P| {
        let (r, phi) = plan.polar(p);
        let d = wrap(phi - a);
        let edge = if outer { 0.0 } else { m };
        d < width
            && r * d.min(PI / 2.0).sin() >= m
            && r * (width - d).min(PI / 2.0).sin() >= m
            && r >= r_in(phi) + m
            && r <= r_out(phi) - edge
    };
    // The lie of the land: the mean uphill direction over the district.
    let t = lay.terrain;
    let (mut gx, mut gy, mut count) = (0.0f32, 0.0f32, 0.0f32);
    for i in 1..6 {
        for j in 1..6 {
            let phi = a + width * i as f32 / 6.0;
            let r = r_in(phi) + (r_out(phi) - r_in(phi)) * j as f32 / 6.0;
            let p = plan.at(phi, r);
            if t.is_water(p) {
                continue;
            }
            let d = 12.5;
            gx += (t.ground_at([p[0] + d, p[1]]) - t.ground_at([p[0] - d, p[1]])) / (2.0 * d);
            gy += (t.ground_at([p[0], p[1] + d]) - t.ground_at([p[0], p[1] - d])) / (2.0 * d);
            count += 1.0;
        }
    }
    let (gx, gy) = (gx / count.max(1.0), gy / count.max(1.0));
    let mid = a + 0.5 * width;
    let pick = rng.below(6);
    let style = if gx.hypot(gy) > 0.035 {
        // Along the contours: level streets, short steep ones between.
        let contour = gy.atan2(gx) + PI / 2.0;
        if outer && pick.is_multiple_of(2) {
            Style::Wavy(contour)
        } else {
            Style::Grid(contour)
        }
    } else if alleys {
        Style::Grid(mid)
    } else {
        match (outer, pick) {
            (_, 0) => Style::Grid(a),
            (_, 1) => Style::Grid(b),
            (false, 2) | (true, 2 | 3) => Style::Wavy(mid + PI / 2.0),
            (false, 3) => Style::Belts,
            _ => Style::Grid(mid),
        }
    };
    let mut size = || 85.0 + 50.0 * rng.unit_f64() as f32;
    let (bu, bv) = if outer {
        // Bigger blocks further out.
        (size() * 1.15, size() * 1.15)
    } else if alleys {
        (size().max(110.0), 0.5 * size().max(110.0))
    } else {
        (size(), size())
    };
    let sway = [
        rng.unit_f64() as f32 * TAU,
        350.0 + 250.0 * rng.unit_f64() as f32,
        18.0 + 14.0 * rng.unit_f64() as f32,
    ];
    let anchor = plan.at(mid, 0.5 * (r_in(mid) + r_out(mid)));
    let anchor = [
        anchor[0] + (rng.unit_f64() as f32 - 0.5) * bu,
        anchor[1] + (rng.unit_f64() as f32 - 0.5) * bv,
    ];
    let reach = plan.reach_m * 1.3;
    let step = 4.0;
    // Every street as a fine polyline, cut to the district below.
    let mut streets: Vec<(Vec<P>, StreetKind, f32)> = Vec::new();
    match style {
        Style::Grid(angle) | Style::Wavy(angle) => {
            let (u, v) = ([angle.cos(), angle.sin()], [-angle.sin(), angle.cos()]);
            let wavy = matches!(style, Style::Wavy(_));
            // Family 0 runs along u, spaced bv apart; family 1 along v, bu
            // apart.
            for family in 0..2 {
                let (dir, across, spacing) = if family == 0 { (u, v, bv) } else { (v, u, bu) };
                let lines = (reach / spacing).ceil() as i32;
                for i in -lines..=lines {
                    let offset = i as f32 * spacing;
                    let kind = if alleys && family == 0 && i.rem_euclid(2) == 1 {
                        StreetKind::Alley
                    } else if !alleys && family == 0 && i == 0 {
                        // The district's high street.
                        StreetKind::Avenue
                    } else {
                        StreetKind::Local
                    };
                    let [phase, wave, amp] = sway;
                    let bend = |s: f32| {
                        if wavy && family == 0 {
                            amp * (TAU * s / wave + phase + 0.7 * i as f32).sin()
                        } else {
                            0.0
                        }
                    };
                    let samples = (2.0 * reach / step) as i32;
                    let pts: Vec<P> = (0..=samples)
                        .map(|k| {
                            let s = -reach + k as f32 * step;
                            let o = offset + bend(s);
                            [
                                anchor[0] + across[0] * o + dir[0] * s,
                                anchor[1] + across[1] * o + dir[1] * s,
                            ]
                        })
                        .collect();
                    let gap = if wavy && family == 0 {
                        25.0
                    } else {
                        0.5 * spacing.max(bu.max(bv))
                    };
                    streets.push((pts, kind, gap));
                }
            }
        }
        Style::Belts => {
            // Arcs following the old town's ring, bv apart...
            let mut k = 1;
            loop {
                let off = k as f32 * bv;
                if (0..=8).all(|j| {
                    let phi = a + width * j as f32 / 8.0;
                    r_in(phi) + off > r_out(phi)
                }) {
                    break;
                }
                let n = (width * (r_in(mid) + off) / step).ceil() as usize;
                let pts = (0..=n)
                    .map(|j| {
                        let phi = a + width * j as f32 / n as f32;
                        plan.at(phi, r_in(phi) + off)
                    })
                    .collect();
                let kind = if k == 2 {
                    StreetKind::Avenue
                } else {
                    StreetKind::Local
                };
                streets.push((pts, kind, 25.0));
                k += 1;
            }
            // ...and radial streets about bu apart at mid-district.
            let r_mid = 0.5 * (r_in(mid) + r_out(mid));
            let count = (width * r_mid / bu).round().max(2.0) as usize;
            for j in 1..count {
                let phi = a + width * j as f32 / count as f32;
                let (p, q) = (plan.at(phi, r_in(phi)), plan.at(phi, r_out(phi)));
                streets.push((line(p, q, step), StreetKind::Local, 0.5 * bu));
            }
        }
    }
    for (pts, kind, gap) in streets {
        // Each stretch inside the district, at least 30 m long.
        let mut run: Vec<P> = Vec::new();
        for (k, &p) in pts.iter().enumerate() {
            let inside = within(p);
            if inside {
                run.push(p);
            }
            if !inside || k + 1 == pts.len() {
                if run.len() >= 2 && dist(run[0], run[run.len() - 1]) >= 30.0 {
                    lay.add(&resample(&run, gap), false, kind);
                }
                run.clear();
            }
        }
    }
}

/// A car-free promenade along the water wherever the town meets a river,
/// lake or the sea: looking out from the centre, a little inland from the
/// near shore, and from the far shore if the town reaches across.
fn promenades(lay: &mut Layout, plan: &Plan) {
    let t = lay.terrain;
    let rays = 240;
    let step = 4.0;
    let mut near: Vec<Option<P>> = Vec::with_capacity(rays);
    let mut far: Vec<Option<P>> = Vec::with_capacity(rays);
    for k in 0..rays {
        let phi = k as f32 * TAU / rays as f32;
        let edge = plan.edge_m(phi);
        let mut r = plan.square_m;
        let mut shore: Option<f32> = None;
        let mut across: Option<f32> = None;
        while r < edge + PROMENADE_M {
            let wet = t.is_water(plan.at(phi, r));
            match (shore, wet) {
                (None, true) => shore = Some(r),
                (Some(_), false) => {
                    across = Some(r);
                    break;
                }
                _ => {}
            }
            r += step;
        }
        near.push(
            shore
                .filter(|&s| s - PROMENADE_M > plan.square_m + 20.0 && s - PROMENADE_M < edge)
                .map(|s| plan.at(phi, s - PROMENADE_M)),
        );
        far.push(
            across
                .filter(|&s| s + PROMENADE_M < edge)
                .map(|s| plan.at(phi, s + PROMENADE_M)),
        );
    }
    for side in [near, far] {
        // Join neighbouring rays' points; a jump means another shore.
        let first = side.iter().position(|p| p.is_none()).unwrap_or(0);
        let mut run: Vec<P> = Vec::new();
        for k in 0..=rays {
            let p = side[(first + k) % rays];
            let joined = match (run.last(), p) {
                (Some(&q), Some(p)) => dist(p, q) < 60.0,
                _ => false,
            };
            if !joined || k == rays {
                if run.len() >= 2 {
                    // The shore is read off a 25 m grid: smooth the steps.
                    let smooth: Vec<P> = (0..run.len())
                        .map(|j| {
                            let (lo, hi) = (j.saturating_sub(3), (j + 3).min(run.len() - 1));
                            let w = (hi - lo + 1) as f32;
                            let sum = run[lo..=hi]
                                .iter()
                                .fold([0.0, 0.0], |s, p| [s[0] + p[0], s[1] + p[1]]);
                            [sum[0] / w, sum[1] / w]
                        })
                        .collect();
                    let pts = resample(&smooth, 25.0);
                    if pts.len() >= 2 && dist(pts[0], pts[pts.len() - 1]) > 100.0 {
                        lay.add(&pts, false, StreetKind::CarFree);
                    }
                }
                run.clear();
            }
            if let Some(p) = p {
                if k < rays {
                    run.push(p);
                }
            }
        }
    }
}

/// The polyline `pts` with points at least `gap_m` apart (ends kept).
fn resample(pts: &[P], gap_m: f32) -> Vec<P> {
    let mut out = vec![pts[0]];
    for &p in &pts[1..pts.len() - 1] {
        if dist(*out.last().expect("not empty"), p) >= gap_m {
            out.push(p);
        }
    }
    let last = pts[pts.len() - 1];
    if out.len() > 1 && dist(out[out.len() - 1], last) < 0.5 * gap_m {
        out.pop();
    }
    out.push(last);
    out
}

/// Trams out along the boulevards and round the old town's ring, a bus
/// round the outer ring and one more across town, each from a station at
/// its first stop. A line keeps only the stretch where every hop runs
/// along the streets with no detour (and, for trams, no car-free street
/// or alley), so it never jumps a gap the land left.
fn transit(city: &mut City, plan: &Plan, metro: bool) {
    let n = plan.spokes.len();
    let spoke = |k: usize| plan.spokes[k % n];
    // Out along boulevard `a`, round the old town's ring the short way,
    // out along boulevard `b`.
    let across = |a: usize, b: usize| -> Vec<P> {
        let (da, db) = (spoke(a), spoke(b));
        let mut pts: Vec<P> = Vec::new();
        let r_out = |d: f32| plan.edge_m(d) - 80.0;
        let spaced = |d: f32| {
            let r0 = plan.old_ring_m(d);
            let count = ((r_out(d) - r0) / 420.0).floor().max(0.0) as usize;
            (1..=count)
                .map(|k| plan.at(d, r0 + (r_out(d) - r0) * k as f32 / count as f32))
                .collect::<Vec<P>>()
        };
        let mut out_a = spaced(da);
        out_a.reverse();
        pts.extend(out_a);
        let mut turn = wrap(db - da);
        if turn > PI {
            turn -= TAU;
        }
        let hops = (turn.abs() / 0.6).ceil().max(1.0) as usize;
        for k in 0..=hops {
            let d = da + turn * k as f32 / hops as f32;
            pts.push(plan.at(d, plan.old_ring_m(d)));
        }
        pts.extend(spaced(db));
        pts
    };
    let half = n / 2;
    let ring_from = spoke(0) + 0.5 * (spoke(1) - spoke(0));
    let outer: Vec<P> = (0..=12)
        .map(|k| {
            let d = ring_from + k as f32 * 0.8 * TAU / 12.0;
            plan.at(d, plan.outer_ring_m(d))
        })
        .collect();
    let lines = [
        ("Tram 1", Vehicle::Tram, across(0, half), 6u32),
        ("Tram 2", Vehicle::Tram, across(1, 1 + half), 6),
        ("Bus 3", Vehicle::Bus, outer, 10),
        ("Bus 4", Vehicle::Bus, across(2, 2 + half), 10),
    ];
    // Metro lines run straight under the town between stations about
    // 700 m apart, crossing beneath the centre.
    let under = |a: usize, b: usize| -> Vec<P> {
        let spaced = |d: f32| {
            let r0 = plan.old_ring_m(d);
            let r1 = plan.edge_m(d) - 100.0;
            let count = ((r1 - r0) / 700.0).floor().max(1.0) as usize;
            (1..=count)
                .map(|k| plan.at(d, r0 + (r1 - r0) * k as f32 / count as f32))
                .collect::<Vec<P>>()
        };
        let (da, db) = (spoke(a), spoke(b));
        let mut pts = spaced(da);
        pts.reverse();
        pts.push(plan.at(da, plan.old_ring_m(da)));
        pts.push(plan.at(db, plan.old_ring_m(db)));
        pts.extend(spaced(db));
        pts
    };
    let mut lines = lines.to_vec();
    if metro && n >= 4 {
        let q = n / 4;
        lines.push(("Metro A", Vehicle::Metro, under(q, q + half), 5));
        lines.push(("Metro B", Vehicle::Metro, under(0, half), 5));
    }
    for (name, vehicle, waypoints, headway_min) in lines {
        let stops = good_stretch(city, vehicle, &waypoints);
        if stops.len() >= 3 {
            city.place_station(stops[0], vehicle);
            city.add_line(LineSpec {
                name: name.into(),
                vehicle,
                stops,
                headway_min,
            });
        }
    }
}

/// The stops for a `vehicle` near `waypoints`: the street corner nearest
/// each, keeping the longest stretch where every hop is a fair ride.
fn good_stretch(city: &City, vehicle: Vehicle, waypoints: &[P]) -> Vec<NodeId> {
    let map = city.street_map.as_ref().expect("a demo town has a map");
    let mut nodes: Vec<NodeId> = waypoints
        .iter()
        .filter_map(|&p| map.nearest_node(p, 30.0))
        .collect();
    nodes.dedup();
    let fair = |a: NodeId, b: NodeId| -> bool {
        let Some(hops) = city.line_hops(vehicle, &[a, b]) else {
            return false;
        };
        let hop = &hops[0];
        let straight = dist(map.nodes[a as usize], map.nodes[b as usize]);
        let on_track = vehicle != Vehicle::Tram
            || hop.nodes.windows(2).all(|w| {
                map.find(w[0], w[1]).is_some_and(|i| {
                    matches!(map.streets[i].kind, StreetKind::Avenue | StreetKind::Local)
                })
            });
        on_track && hop.metres <= 1.5 * straight + 60.0
    };
    let mut best: Vec<NodeId> = Vec::new();
    let mut run: Vec<NodeId> = Vec::new();
    for &node in &nodes {
        match run.last() {
            Some(&last) if !fair(last, node) => {
                if run.len() > best.len() {
                    best = std::mem::take(&mut run);
                }
                run = vec![node];
            }
            _ => run.push(node),
        }
    }
    if run.len() > best.len() {
        best = run;
    }
    best
}

/// The flattest, driest spot near the middle of the map, scored on a
/// 50 m lattice with a little seeded variety. With `shore`, the flattest
/// spot about 450 m from the water instead: a harbour or lakeside town.
fn find_centre(t: &Terrain, size_m: f32, shore: bool, rng: &mut Rng) -> P {
    let mid = size_m / 2.0;
    let mut best = ([mid, mid], f32::MAX);
    let steps = 30;
    for a in -steps..=steps {
        for b in -steps..=steps {
            let p = [mid + a as f32 * 50.0, mid + b as f32 * 50.0];
            if t.is_water(p) {
                continue;
            }
            // Water and steep ground within 500 m make a poor centre.
            let mut wet = 0;
            let mut steep = 0f32;
            for r in [150.0f32, 350.0, 500.0] {
                for s in 0..8 {
                    let ang = s as f32 * std::f32::consts::FRAC_PI_4;
                    let q = [p[0] + r * ang.cos(), p[1] + r * ang.sin()];
                    wet += t.is_water(q) as u32;
                    steep += t.slope_at(q);
                }
            }
            let dist = (p[0] - mid).hypot(p[1] - mid);
            let water = if shore {
                // Distance to the nearest water, looking 16 ways.
                let mut near = 2_000.0f32;
                for s in 0..16 {
                    let ang = s as f32 * std::f32::consts::TAU / 16.0;
                    let mut r = 100.0;
                    while r < near {
                        if t.is_water([p[0] + r * ang.cos(), p[1] + r * ang.sin()]) {
                            near = r;
                            break;
                        }
                        r += 50.0;
                    }
                }
                (near - 450.0).abs() / 200.0
            } else {
                wet as f32 * 0.08
            };
            let score = steep / 24.0 * 20.0
                + t.slope_at(p) * 20.0
                + water
                + dist / 1_500.0
                + rng.unit_f64() as f32 * 0.15;
            if score < best.1 {
                best = (p, score);
            }
        }
    }
    best.0
}

/// Can a street run from `p` to `q`: gentle enough end to end and along
/// the way? Water is judged separately.
fn fits(t: &Terrain, p: P, q: P) -> bool {
    // Every 20 m or so, the climb since the last sample stays gentle; over
    // water the deck runs level, so only the shore ends count.
    let len = (q[0] - p[0]).hypot(q[1] - p[1]).max(1.0);
    let steps = (len / 20.0).ceil().max(1.0) as usize;
    let piece = len / steps as f32;
    let at = |s: usize| {
        let f = s as f32 / steps as f32;
        [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f]
    };
    let mut last: Option<(usize, f32)> = None;
    for s in 0..=steps {
        let x = at(s);
        if t.is_water(x) {
            continue;
        }
        let h = t.ground_at(x);
        if let Some((k, hk)) = last {
            if (h - hk).abs() / (piece * (s - k) as f32) > MAX_STREET_GRADE {
                return false;
            }
        }
        last = Some((s, h));
    }
    true
}

/// Does the straight line from `p` to `q` touch water? Checked every metre,
/// finer than [`City::is_bridge`], so a street the town keeps dry is never
/// taken for a bridge.
fn crosses_water(t: &Terrain, p: P, q: P) -> bool {
    let steps = (q[0] - p[0]).hypot(q[1] - p[1]).ceil().max(1.0) as usize;
    (0..=steps).any(|s| {
        let f = s as f32 / steps as f32;
        t.is_water([p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f])
    })
}

/// Removes every street not joined to the largest connected group of
/// streets, so the town is one piece.
fn keep_largest_component(map: &mut crate::StreetMap) {
    let n = map.nodes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for s in &map.streets {
        let (a, b) = (
            root(&mut parent, s.a as usize),
            root(&mut parent, s.b as usize),
        );
        if a != b {
            parent[a.max(b)] = a.min(b);
        }
    }
    let mut size = vec![0usize; n];
    for s in &map.streets {
        size[root(&mut parent, s.a as usize)] += 1;
    }
    let Some(main) = (0..n).max_by_key(|&r| (size[r], std::cmp::Reverse(r))) else {
        return;
    };
    map.streets
        .retain(|s| root(&mut parent, s.a as usize) == main);
}

/// Trims stubs: streets that end in nothing where the town's edge cut the
/// grid, up to `rounds` segments deep.
fn prune_dead_ends(map: &mut crate::StreetMap, rounds: usize) {
    for _ in 0..rounds {
        let mut degree = vec![0u32; map.nodes.len()];
        for s in &map.streets {
            degree[s.a as usize] += 1;
            degree[s.b as usize] += 1;
        }
        let before = map.streets.len();
        map.streets
            .retain(|s| degree[s.a as usize] > 1 && degree[s.b as usize] > 1);
        if map.streets.len() == before {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_towns_fit_the_land() {
        for (seed, form) in [
            (1, Landform::RiverValley),
            (2, Landform::Lakes),
            (3, Landform::Highlands),
            (11, Landform::Highlands),
            (5, Landform::Flat),
            (6, Landform::Hills),
            (7, Landform::Coast),
        ] {
            let side = crate::layout::MAP_SIDE_M;
            let city = demo_town(seed, form, side, crate::layout::MAP_MARGIN_M);
            let t = city.terrain.as_ref().unwrap();
            let map = city.street_map.as_ref().unwrap();
            // The whole town lies on the map the viewer shows.
            for p in &map.nodes {
                assert!(
                    (0.0..=side).contains(&p[0]) && (0.0..=side).contains(&p[1]),
                    "{form:?}: node {p:?} off the {side} m map"
                );
            }
            assert!(
                map.streets.len() > 300,
                "{form:?}: {} streets",
                map.streets.len()
            );
            assert!(
                city.lines.len() >= 2,
                "{form:?}: {} lines",
                city.lines.len()
            );
            assert!(!city.can_undo());
            let h = &city.node_heights;
            for s in &map.streets {
                let len = map.length(s).max(1.0);
                let grade = (h[s.b as usize] - h[s.a as usize]).abs() / len;
                assert!(grade <= MAX_STREET_GRADE + 0.01, "{form:?}: grade {grade}");
                if city.is_bridge(s.a, s.b) {
                    assert_eq!(
                        s.kind,
                        StreetKind::Avenue,
                        "{form:?}: only avenues bridge water"
                    );
                }
            }
            // Each line rides along the streets from stop to stop with no
            // detour (it never jumps a gap the land left), and trams keep
            // off car-free streets and alleys.
            for line in &city.lines {
                let hops = city.line_hops(line.vehicle, &line.stops);
                let hops =
                    hops.unwrap_or_else(|| panic!("{form:?}: {} stops not joined", line.name));
                for (h, w) in hops.iter().zip(line.stops.windows(2)) {
                    let (p, q) = (map.nodes[w[0] as usize], map.nodes[w[1] as usize]);
                    let straight = (q[0] - p[0]).hypot(q[1] - p[1]);
                    assert!(
                        h.metres <= 1.5 * straight + 60.0,
                        "{form:?}: {} rides {} m between stops {straight} m apart",
                        line.name,
                        h.metres
                    );
                    if line.vehicle == Vehicle::Tram {
                        for s in h.nodes.windows(2) {
                            let kind = map.streets[map.find(s[0], s[1]).unwrap()].kind;
                            assert!(
                                matches!(kind, StreetKind::Avenue | StreetKind::Local),
                                "{form:?}: {} runs along a {kind:?} street",
                                line.name
                            );
                        }
                    }
                }
            }
            // One piece: every street reachable from every other on foot.
            let from = map.streets[0].a;
            let reach = lc_network::dijkstra(&city.network, from, lc_network::Profile::Walk);
            assert!(map.streets.iter().all(|s| reach[s.a as usize].is_some()));
            assert!(city.land.parcels.iter().all(|p| !t.is_water(p.front[0])));
        }
    }

    /// A superblock town threads lanes through every block: a good share
    /// of its street length is lane, they all join the rest (nothing was
    /// cut off and pruned), and the metro runs under the centre.
    #[test]
    fn superblocks_are_threaded_with_lanes() {
        let terrain = Terrain::generate(31, Landform::Flat, [0.0, 0.0], 6_000.0, 25.0);
        let style = TownStyle {
            pattern: Pattern::Superblocks,
            reach_m: 900.0,
            metro: true,
            ..TownStyle::default()
        };
        let city = town_styled(31, terrain, 6_000.0, &style);
        let map = city.street_map.as_ref().unwrap();
        let length = |kind: StreetKind| -> f32 {
            map.streets
                .iter()
                .filter(|s| s.kind == kind)
                .map(|s| dist(map.nodes[s.a as usize], map.nodes[s.b as usize]))
                .sum()
        };
        let (lanes, avenues) = (length(StreetKind::Alley), length(StreetKind::Avenue));
        // 6 x 6 superblocks of 4 blocks, each with about 300 m of lanes.
        assert!(lanes > 30_000.0, "{lanes} m of lanes");
        assert!(avenues > 20_000.0, "{avenues} m of avenues");
        // A lane never ends in the middle of a block.
        let mut degree = vec![0u32; map.nodes.len()];
        for s in &map.streets {
            degree[s.a as usize] += 1;
            degree[s.b as usize] += 1;
        }
        let used = degree.iter().filter(|&&d| d > 0).count();
        let dead = degree.iter().filter(|&&d| d == 1).count();
        assert!(dead * 50 < used, "{dead} dead ends of {used} junctions");
        assert!(
            city.lines
                .iter()
                .filter(|l| l.vehicle == Vehicle::Metro)
                .count()
                == 2
        );
        assert!(city.lines.len() >= 5);
    }

    #[test]
    fn the_same_seed_gives_the_same_town() {
        let a = demo_town(5, Landform::Hills, 6_000.0, 1_000.0);
        let b = demo_town(5, Landform::Hills, 6_000.0, 1_000.0);
        let c = demo_town(6, Landform::Hills, 6_000.0, 1_000.0);
        assert_eq!(a.street_map, b.street_map);
        assert_eq!(a.lines, b.lines);
        assert_ne!(a.street_map, c.street_map);
    }
}
