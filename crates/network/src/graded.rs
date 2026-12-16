//! The ground as the city stands on it: the terrain on a grid fine enough
//! to draw, with smooth shores, graded to the streets (cuttings and
//! embankments, level junctions). The simulation decides it, so what it
//! checks (how steep a lot is) and what the viewer draws are the same
//! ground; the viewer only colours and shades it.
//!
//! [`GradedGround::new`] builds the natural ground once per terrain;
//! [`GradedGround::grade`] grades it to the streets, again only near the
//! streets that changed since the last call.

use crate::streetmap::StreetKind;
use crate::terrain::{Terrain, WET_M};
use crate::NodeId;
use std::collections::BTreeMap;

/// Junctions are level this far beyond their widest street's sidewalk.
pub const JUNCTION_MARGIN_M: f32 = 1.5;
/// Over this distance a street eases from a level junction into its grade.
pub const JUNCTION_EASE_M: f32 = 14.0;
/// Beyond a street's graded width the ground blends back to its natural
/// slope over this distance, metres.
pub const BLEND_M: f32 = 16.0;
/// How far the shore reshapes the ground below the water level.
const SHORE_DROP_M: f32 = 4.0;
/// Cell of the coarse index of streets, metres.
const INDEX_CELL_M: f32 = 60.0;

/// Half the width of a street of `kind`, sidewalks included, metres: as
/// the viewer draws it.
pub fn street_half_m(kind: StreetKind) -> f32 {
    match kind {
        StreetKind::CarFree => 3.0,
        StreetKind::Local => 6.5,
        StreetKind::Avenue => 10.5,
        StreetKind::Expressway => 11.0,
        StreetKind::Removed => 0.0,
        StreetKind::Alley => 2.0,
    }
}

/// A street the ground is graded to: its end nodes and half its width
/// (zero for a removed street, which nothing is graded to).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradedStreet {
    pub a: NodeId,
    pub b: NodeId,
    pub half_m: f32,
}

fn cell_key(cx: i32, cy: i32) -> i64 {
    ((cx as i64) << 32) | (cy as u32 as i64)
}

/// Heights of the streets: each runs straight between its two end nodes'
/// heights, except that where three or more streets meet the junction is
/// level, and the streets ease into it. Answers "how high is the street
/// surface at this point": the same for the ground graded under the
/// streets, the street surfaces drawn and the traffic on them.
pub struct StreetLevels<'a> {
    streets: &'a [GradedStreet],
    positions: &'a [[f32; 2]],
    heights: &'a [f32],
    cells: BTreeMap<i64, Vec<u32>>,
    junction_cells: BTreeMap<i64, Vec<u32>>,
    /// Radius of the level area round each junction node; 0 elsewhere.
    plateau: Vec<f32>,
}

impl<'a> StreetLevels<'a> {
    pub fn new(streets: &'a [GradedStreet], positions: &'a [[f32; 2]], heights: &'a [f32]) -> Self {
        let mut out = StreetLevels {
            streets,
            positions,
            heights,
            cells: BTreeMap::new(),
            junction_cells: BTreeMap::new(),
            plateau: vec![0.0; heights.len()],
        };
        if heights.is_empty() {
            return out;
        }
        let c = INDEX_CELL_M;
        let mut neighbours: Vec<Vec<NodeId>> = vec![Vec::new(); heights.len()];
        let mut widest = vec![0f32; heights.len()];
        for (i, s) in streets.iter().enumerate() {
            if s.half_m <= 0.0 || s.a == s.b {
                continue;
            }
            for (n, m) in [(s.a, s.b), (s.b, s.a)] {
                let list = &mut neighbours[n as usize];
                if !list.contains(&m) {
                    list.push(m);
                }
                widest[n as usize] = widest[n as usize].max(s.half_m);
            }
            let (p, q) = (positions[s.a as usize], positions[s.b as usize]);
            for cx in (p[0].min(q[0]) / c).floor() as i32..=(p[0].max(q[0]) / c).floor() as i32 {
                for cy in (p[1].min(q[1]) / c).floor() as i32..=(p[1].max(q[1]) / c).floor() as i32
                {
                    out.cells
                        .entry(cell_key(cx, cy))
                        .or_default()
                        .push(i as u32);
                }
            }
        }
        for n in 0..heights.len() {
            if neighbours[n].len() < 3 {
                continue;
            }
            out.plateau[n] = widest[n] + JUNCTION_MARGIN_M;
            let reach = out.plateau[n] + JUNCTION_EASE_M;
            let [x, y] = positions[n];
            for cx in ((x - reach) / c).floor() as i32..=((x + reach) / c).floor() as i32 {
                for cy in ((y - reach) / c).floor() as i32..=((y + reach) / c).floor() as i32 {
                    out.junction_cells
                        .entry(cell_key(cx, cy))
                        .or_default()
                        .push(n as u32);
                }
            }
        }
        out
    }

    /// No heights: flat land.
    pub fn flat(&self) -> bool {
        self.heights.is_empty()
    }

    /// The street surface height nearest `p` within `radius` metres, and
    /// how far away that street's centre line is.
    pub fn nearest(&self, p: [f32; 2], radius: f32) -> Option<(f32, f32)> {
        if self.flat() {
            return None;
        }
        let c = INDEX_CELL_M;
        let r = (radius / c).ceil() as i32;
        let (cx0, cy0) = ((p[0] / c).floor() as i32, (p[1] / c).floor() as i32);
        let mut best: Option<(f32, f32)> = None;
        let mut visit = |cx: i32, cy: i32| {
            let gx = (cx as f32 * c - p[0])
                .max(0.0)
                .max(p[0] - (cx + 1) as f32 * c);
            let gy = (cy as f32 * c - p[1])
                .max(0.0)
                .max(p[1] - (cy + 1) as f32 * c);
            if gx.hypot(gy) > best.map_or(radius, |b| b.1) {
                return;
            }
            for &i in self.cells.get(&cell_key(cx, cy)).into_iter().flatten() {
                let (h, d) = self.along(i as usize, p);
                if d <= radius && best.is_none_or(|b| d < b.1) {
                    best = Some((h, d));
                }
            }
        };
        visit(cx0, cy0);
        for cx in cx0 - r..=cx0 + r {
            for cy in cy0 - r..=cy0 + r {
                if cx != cx0 || cy != cy0 {
                    visit(cx, cy);
                }
            }
        }
        best.map(|(h, d)| (self.level(p, h), d))
    }

    /// Height on the straight grade of street `i` at the point nearest
    /// `p`, and the distance; junctions are not levelled (see `level`).
    pub fn along(&self, i: usize, p: [f32; 2]) -> (f32, f32) {
        let s = self.streets[i];
        let (a, b) = (self.positions[s.a as usize], self.positions[s.b as usize]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (ha, hb) = (self.heights[s.a as usize], self.heights[s.b as usize]);
        (
            ha + (hb - ha) * t,
            (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy),
        )
    }

    /// Levels a street height `h` found at `p` towards a junction there:
    /// all of the junction's height within its level area, easing back to
    /// `h` over the next few metres.
    pub fn level(&self, p: [f32; 2], h: f32) -> f32 {
        let c = INDEX_CELL_M;
        let Some(list) = self.junction_cells.get(&cell_key(
            (p[0] / c).floor() as i32,
            (p[1] / c).floor() as i32,
        )) else {
            return h;
        };
        // Where two junctions' areas overlap, a blend of both keeps the
        // surface continuous.
        let (mut w, mut sum, mut sum_h) = (0f32, 0f32, 0f32);
        for &n in list {
            let q = self.positions[n as usize];
            let d = (p[0] - q[0]).hypot(p[1] - q[1]);
            let t = (1.0 - (d - self.plateau[n as usize]) / JUNCTION_EASE_M).min(1.0);
            if t <= 0.0 {
                continue;
            }
            let e = t * t * (3.0 - 2.0 * t);
            w = w.max(e);
            sum += e;
            sum_h += e * self.heights[n as usize];
        }
        if w <= 0.0 {
            return h;
        }
        h + (sum_h / sum - h) * w
    }
}

/// Grid points `[i0, i1, j0, j1]`, inclusive.
type Rect = [usize; 4];

/// How a street was graded last time: its ends (by position, the lower
/// first) and, for comparing, its width and end heights.
type Drawn = BTreeMap<[u32; 4], Vec<[u32; 3]>>;

/// The ground on a grid fine enough to draw: heights graded to the
/// streets, water depths. See the module docs.
#[derive(Clone, Debug, Default)]
pub struct GradedGround {
    /// Position of grid point (0, 0), metres.
    pub origin: [f32; 2],
    pub cell_m: f32,
    pub nx: usize,
    pub ny: usize,
    /// Ground before grading, per point, row by row (`i + j * nx`).
    pub natural: Vec<f32>,
    /// Ground graded to the streets, per point.
    pub height: Vec<f32>,
    /// Water depth per point; 0 on dry land.
    pub depth: Vec<f32>,
    /// The streets graded to so far: an empty map grades everything.
    drawn: Drawn,
    /// Graded at least once.
    graded: bool,
}

impl GradedGround {
    /// The natural ground of `terrain` on a grid fine enough to draw:
    /// generated land is generated again twice as fine, hand-made land
    /// sampled at twice its resolution. Steep banks and ridge crests are
    /// rounded off a little, and the ground is reshaped across the shore
    /// so the shoreline is a smooth curve, not steps along the grid.
    pub fn new(terrain: &Terrain) -> Self {
        let fine = terrain.refined(2);
        let (src, k) = match &fine {
            Some(f) => (f, 1usize),
            None => (terrain, 2usize),
        };
        let (snx, sny) = (src.nx, src.ny);
        let nx = k * (snx - 1) + 1;
        let ny = k * (sny - 1) + 1;
        let sample = |f: &[f32], i: usize, j: usize| -> f32 {
            let (fi, fj) = (i as f32 / k as f32, j as f32 / k as f32);
            let (i0, j0) = ((fi as usize).min(snx - 2), (fj as usize).min(sny - 2));
            let (tx, ty) = (fi - i0 as f32, fj - j0 as f32);
            let at = |a: usize, b: usize| f[a + b * snx];
            (at(i0, j0) * (1.0 - tx) + at(i0 + 1, j0) * tx) * (1.0 - ty)
                + (at(i0, j0 + 1) * (1.0 - tx) + at(i0 + 1, j0 + 1) * tx) * ty
        };
        // The water surface, spread a few grid points onto the dry land
        // round it: interpolated, it stays level up to the shore instead
        // of bulging where wet and dry points are averaged.
        let mut surface: Vec<f32> = (0..snx * sny)
            .map(|v| {
                if src.water[v] > WET_M {
                    src.ground[v] + src.water[v]
                } else {
                    f32::NAN
                }
            })
            .collect();
        spread_max(&mut surface, snx, sny, 3);
        let wet_src: Vec<f32> = src
            .water
            .iter()
            .map(|&w| if w > WET_M { 1.0 } else { 0.0 })
            .collect();
        let n = nx * ny;
        let mut natural = vec![0f32; n];
        let mut level = vec![0f32; n];
        let mut wet = vec![0f32; n];
        for j in 0..ny {
            for i in 0..nx {
                let v = i + j * nx;
                natural[v] = sample(&src.ground, i, j);
                level[v] = sample(&surface, i, j);
                wet[v] = sample(&wet_src, i, j);
            }
        }
        smooth_grid(&mut natural, nx, ny, 2);
        // The shore is where the smoothed share of wet points around
        // crosses one half; the ground is reshaped across it, down through
        // the water level, blending back to the land and the bed within a
        // few metres either side.
        smooth_grid(&mut wet, nx, ny, 1);
        let mut depth = vec![0f32; n];
        for v in 0..n {
            if level[v].is_nan() {
                continue;
            }
            let s = wet[v] - 0.5;
            let w = 1.0 - smoothstep(0.0, 0.5, s.abs());
            let mut g = (level[v] - SHORE_DROP_M * s) * w + natural[v] * (1.0 - w);
            // Strictly below the water inside the shore, above it outside.
            g = if s > 0.0 {
                g.min(level[v] - 0.6 * s)
            } else {
                g.max(level[v] - 0.6 * s)
            };
            natural[v] = g;
            depth[v] = (level[v] - g).max(0.0);
        }
        let height = natural.clone();
        GradedGround {
            origin: src.origin,
            cell_m: src.cell_m / k as f32,
            nx,
            ny,
            natural,
            height,
            depth,
            drawn: BTreeMap::new(),
            graded: false,
        }
    }

    /// Grades the ground to `streets` (node `positions` and `heights`):
    /// within a street's width and one grid cell beyond, the ground takes
    /// the street's height (level at junctions, see [`StreetLevels`]),
    /// then blends back to the natural slope over [`BLEND_M`]. The extra
    /// cell keeps every ground triangle under a street graded, so none
    /// tilts up through it. Water is left as it is, so bridges stand over
    /// it. Only the ground near streets that changed since the last call
    /// is graded again. Returns the areas that changed,
    /// `[min_x, min_y, max_x, max_y]`.
    pub fn grade(
        &mut self,
        streets: &[GradedStreet],
        positions: &[[f32; 2]],
        heights: &[f32],
    ) -> Vec<[f32; 4]> {
        let levels = StreetLevels::new(streets, positions, heights);
        let mut now: Drawn = BTreeMap::new();
        let mut boxes: BTreeMap<[u32; 4], [f32; 4]> = BTreeMap::new();
        for s in streets {
            if s.half_m <= 0.0 || s.a == s.b {
                continue;
            }
            let (mut p, mut q) = (positions[s.a as usize], positions[s.b as usize]);
            let (mut hp, mut hq) = (
                heights.get(s.a as usize).copied().unwrap_or(0.0),
                heights.get(s.b as usize).copied().unwrap_or(0.0),
            );
            if (q[0], q[1]) < (p[0], p[1]) {
                std::mem::swap(&mut p, &mut q);
                std::mem::swap(&mut hp, &mut hq);
            }
            let key = [
                p[0].to_bits(),
                p[1].to_bits(),
                q[0].to_bits(),
                q[1].to_bits(),
            ];
            now.entry(key)
                .or_default()
                .push([s.half_m.to_bits(), hp.to_bits(), hq.to_bits()]);
            boxes.insert(
                key,
                [
                    p[0].min(q[0]),
                    p[1].min(q[1]),
                    p[0].max(q[0]),
                    p[1].max(q[1]),
                ],
            );
        }
        for list in now.values_mut() {
            list.sort_unstable();
        }
        let whole = [
            self.origin[0],
            self.origin[1],
            self.origin[0] + (self.nx - 1) as f32 * self.cell_m,
            self.origin[1] + (self.ny - 1) as f32 * self.cell_m,
        ];
        // A street reaches this far: its width and grading, and the level
        // junctions at its ends that the streets beside it ease into.
        let reach = 2.0 * (street_half_m(StreetKind::Expressway) + JUNCTION_MARGIN_M)
            + JUNCTION_EASE_M
            + self.cell_m.max(3.0)
            + BLEND_M;
        let grow = |b: [f32; 4]| [b[0] - reach, b[1] - reach, b[2] + reach, b[3] + reach];
        let changed: Vec<[f32; 4]> = if !self.graded {
            vec![whole]
        } else {
            let unbox = |k: &[u32; 4]| {
                let f = k.map(f32::from_bits);
                [
                    f[0].min(f[2]),
                    f[1].min(f[3]),
                    f[0].max(f[2]),
                    f[1].max(f[3]),
                ]
            };
            let mut out: Vec<[f32; 4]> = now
                .iter()
                .filter(|(k, v)| self.drawn.get(*k) != Some(*v))
                .map(|(k, _)| grow(boxes[k]))
                .collect();
            out.extend(
                self.drawn
                    .keys()
                    .filter(|k| !now.contains_key(*k))
                    .map(|k| grow(unbox(k))),
            );
            out
        };
        self.drawn = now;
        self.graded = true;
        let rects = merge_rects(changed.iter().filter_map(|b| self.rect_of(*b)).collect());
        for &r in &rects {
            self.grade_in(streets, &levels, r);
        }
        changed
    }

    /// Grid points within a box in metres, if any.
    fn rect_of(&self, [x0, y0, x1, y1]: [f32; 4]) -> Option<Rect> {
        let c = self.cell_m;
        let i0 = ((x0 - self.origin[0]) / c).floor().max(0.0) as usize;
        let i1 = ((x1 - self.origin[0]) / c).ceil().min((self.nx - 1) as f32);
        let j0 = ((y0 - self.origin[1]) / c).floor().max(0.0) as usize;
        let j1 = ((y1 - self.origin[1]) / c).ceil().min((self.ny - 1) as f32);
        if i1 < 0.0 || j1 < 0.0 {
            return None;
        }
        let (i1, j1) = (i1 as usize, j1 as usize);
        (i0 <= i1 && j0 <= j1).then_some([i0, i1, j0, j1])
    }

    /// [`GradedGround::grade`] for the grid points in one rectangle.
    fn grade_in(
        &mut self,
        streets: &[GradedStreet],
        levels: &StreetLevels,
        [ri0, ri1, rj0, rj1]: Rect,
    ) {
        let nx = self.nx;
        for j in rj0..=rj1 {
            let row = j * nx;
            self.height[row + ri0..=row + ri1]
                .copy_from_slice(&self.natural[row + ri0..=row + ri1]);
        }
        if levels.flat() {
            return;
        }
        let w = ri1 - ri0 + 1;
        let at = |i: usize, j: usize| i - ri0 + (j - rj0) * w;
        let len = w * (rj1 - rj0 + 1);
        let mut weight = vec![0f32; len];
        let mut dist = vec![f32::INFINITY; len];
        let mut target = vec![0f32; len];
        let (ox, oy, c) = (self.origin[0], self.origin[1], self.cell_m);
        for (s, st) in streets.iter().enumerate() {
            if st.half_m <= 0.0 || st.a == st.b {
                continue;
            }
            let inner = st.half_m + c.max(3.0);
            let reach = inner + BLEND_M;
            let (a, b) = (
                levels.positions[st.a as usize],
                levels.positions[st.b as usize],
            );
            let lo_i = ((a[0].min(b[0]) - reach - ox) / c).floor();
            let hi_i = ((a[0].max(b[0]) + reach - ox) / c).ceil();
            let lo_j = ((a[1].min(b[1]) - reach - oy) / c).floor();
            let hi_j = ((a[1].max(b[1]) + reach - oy) / c).ceil();
            if hi_i < ri0 as f32 || hi_j < rj0 as f32 || lo_i > ri1 as f32 || lo_j > rj1 as f32 {
                continue;
            }
            let (i0, i1) = (
                (lo_i.max(ri0 as f32)) as usize,
                (hi_i.min(ri1 as f32)) as usize,
            );
            let (j0, j1) = (
                (lo_j.max(rj0 as f32)) as usize,
                (hi_j.min(rj1 as f32)) as usize,
            );
            for j in j0..=j1 {
                for i in i0..=i1 {
                    if self.depth[i + j * nx] > WET_M {
                        continue;
                    }
                    let v = at(i, j);
                    let (h, d) = levels.along(s, [ox + i as f32 * c, oy + j as f32 * c]);
                    if d >= reach {
                        continue;
                    }
                    let t = if d <= inner {
                        1.0
                    } else {
                        1.0 - (d - inner) / BLEND_M
                    };
                    let wt = t * t * (3.0 - 2.0 * t);
                    // The most fully graded street wins; among streets that
                    // grade a point fully, the nearest, as
                    // `StreetLevels::nearest` picks.
                    if wt > weight[v] || (wt == weight[v] && d < dist[v]) {
                        weight[v] = wt;
                        dist[v] = d;
                        target[v] = h;
                    }
                }
            }
        }
        for j in rj0..=rj1 {
            for i in ri0..=ri1 {
                let v = at(i, j);
                if weight[v] <= 0.0 {
                    continue;
                }
                let g = i + j * nx;
                let h = levels.level([ox + i as f32 * c, oy + j as f32 * c], target[v]);
                self.height[g] = self.natural[g] + (h - self.natural[g]) * weight[v];
            }
        }
    }

    /// Ground height at `p` as drawn: on the grid's triangles, each cell
    /// split along the diagonal from (i + 1, j) to (i, j + 1), so what
    /// stands on the ground meets it exactly.
    pub fn height_at(&self, p: [f32; 2]) -> f32 {
        self.on_triangles(&self.height, p)
    }

    /// Water depth at `p` as drawn, metres; zero on land.
    pub fn depth_at(&self, p: [f32; 2]) -> f32 {
        self.on_triangles(&self.depth, p).max(0.0)
    }

    pub fn is_water(&self, p: [f32; 2]) -> bool {
        self.depth_at(p) > WET_M
    }

    /// A per-point field at `p`, on the triangles the ground is drawn with.
    fn on_triangles(&self, f: &[f32], p: [f32; 2]) -> f32 {
        let fx = ((p[0] - self.origin[0]) / self.cell_m).clamp(0.0, (self.nx - 1) as f32);
        let fy = ((p[1] - self.origin[1]) / self.cell_m).clamp(0.0, (self.ny - 1) as f32);
        let (i, j) = (
            (fx as usize).min(self.nx - 2),
            (fy as usize).min(self.ny - 2),
        );
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let at = |a: usize, b: usize| f[a + b * self.nx];
        if tx + ty <= 1.0 {
            at(i, j) + (at(i + 1, j) - at(i, j)) * tx + (at(i, j + 1) - at(i, j)) * ty
        } else {
            at(i + 1, j + 1)
                + (at(i, j + 1) - at(i + 1, j + 1)) * (1.0 - tx)
                + (at(i + 1, j) - at(i + 1, j + 1)) * (1.0 - ty)
        }
    }

    /// Steepest slope of the ground as graded between any two of
    /// `points`: how much a building standing on them must step or be dug
    /// in. Rise over run.
    pub fn grade_across(&self, points: &[[f32; 2]]) -> f32 {
        let h: Vec<f32> = points.iter().map(|&p| self.height_at(p)).collect();
        let mut g = 0f32;
        for a in 0..points.len() {
            for b in a + 1..points.len() {
                let run = (points[a][0] - points[b][0]).hypot(points[a][1] - points[b][1]);
                if run > 1.0 {
                    g = g.max((h[a] - h[b]).abs() / run);
                }
            }
        }
        g
    }
}

/// Rectangles merged until none overlap (or touch), so no point is done
/// twice.
fn merge_rects(mut out: Vec<Rect>) -> Vec<Rect> {
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for a in 0..out.len() {
            for b in a + 1..out.len() {
                let (p, q) = (out[a], out[b]);
                if p[0] > q[1] + 1 || q[0] > p[1] + 1 || p[2] > q[3] + 1 || q[2] > p[3] + 1 {
                    continue;
                }
                out[a] = [
                    p[0].min(q[0]),
                    p[1].max(q[1]),
                    p[2].min(q[2]),
                    p[3].max(q[3]),
                ];
                out.remove(b);
                merged = true;
                break 'outer;
            }
        }
    }
    out
}

/// Spreads the defined (non-NaN) values of an nx by ny grid `passes`
/// points onto undefined neighbours, taking the highest neighbour.
fn spread_max(f: &mut [f32], nx: usize, ny: usize, passes: usize) {
    for _ in 0..passes {
        let prev = f.to_vec();
        for j in 0..ny {
            for i in 0..nx {
                let v = i + j * nx;
                if !prev[v].is_nan() {
                    continue;
                }
                let mut best = f32::NAN;
                for b in j.saturating_sub(1)..=(j + 1).min(ny - 1) {
                    for a in i.saturating_sub(1)..=(i + 1).min(nx - 1) {
                        let w = prev[a + b * nx];
                        if !w.is_nan() && (best.is_nan() || w > best) {
                            best = w;
                        }
                    }
                }
                f[v] = best;
            }
        }
    }
}

/// Blurs an nx by ny grid in place: `passes` of a 1-4-6-4-1 filter each
/// way.
fn smooth_grid(f: &mut [f32], nx: usize, ny: usize, passes: usize) {
    const K: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
    let mut tmp = vec![0f32; f.len()];
    for _ in 0..passes {
        for j in 0..ny {
            for i in 0..nx {
                let mut sum = 0.0;
                for (k, w) in K.iter().enumerate() {
                    let a = (i as isize + k as isize - 2).clamp(0, nx as isize - 1) as usize;
                    sum += w * f[a + j * nx];
                }
                tmp[i + j * nx] = sum;
            }
        }
        for j in 0..ny {
            for i in 0..nx {
                let mut sum = 0.0;
                for (k, w) in K.iter().enumerate() {
                    let b = (j as isize + k as isize - 2).clamp(0, ny as isize - 1) as usize;
                    sum += w * tmp[i + b * nx];
                }
                f[i + j * nx] = sum;
            }
        }
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;
    use crate::terrain::Landform;

    fn hills() -> Terrain {
        Terrain::generate(3, Landform::Hills, [-500.0, -500.0], 2000.0, 25.0)
    }

    /// A random street map on `t`: a jittered grid, with the heights the
    /// city gives nodes (the ground).
    fn streets(t: &Terrain, seed: u64) -> (Vec<[f32; 2]>, Vec<f32>, Vec<GradedStreet>) {
        let mut rng = Rng::new(seed);
        let n = 6;
        let mut pos = Vec::new();
        for j in 0..n {
            for i in 0..n {
                let jit = |rng: &mut Rng| (rng.unit_f64() as f32 - 0.5) * 40.0;
                pos.push([
                    i as f32 * 180.0 + jit(&mut rng),
                    j as f32 * 180.0 + jit(&mut rng),
                ]);
            }
        }
        let heights = pos.iter().map(|&p| t.ground_at(p)).collect();
        let kinds = [
            StreetKind::Local,
            StreetKind::Avenue,
            StreetKind::Alley,
            StreetKind::CarFree,
        ];
        let mut s = Vec::new();
        for j in 0..n {
            for i in 0..n {
                let v = (i + j * n) as u32;
                if i + 1 < n && rng.below(5) > 0 {
                    let k = kinds[rng.below(4) as usize];
                    s.push(GradedStreet {
                        a: v,
                        b: v + 1,
                        half_m: street_half_m(k),
                    });
                }
                if j + 1 < n && rng.below(5) > 0 {
                    let k = kinds[rng.below(4) as usize];
                    s.push(GradedStreet {
                        a: v,
                        b: v + n as u32,
                        half_m: street_half_m(k),
                    });
                }
            }
        }
        (pos, heights, s)
    }

    #[test]
    fn grading_only_near_changes_matches_grading_everything() {
        // Oracle: grading only round the streets that changed gives the
        // same ground as grading the whole map afresh.
        let t = hills();
        let base = GradedGround::new(&t);
        for seed in 0..6 {
            let (pos, h, mut s) = streets(&t, seed);
            let mut local = base.clone();
            local.grade(&s, &pos, &h);
            let mut rng = Rng::new(seed + 100);
            for _ in 0..4 {
                // Remove one street and widen another.
                let k = rng.below(s.len() as u64) as usize;
                s.remove(k);
                let k = rng.below(s.len() as u64) as usize;
                s[k].half_m = street_half_m(StreetKind::Avenue);
                let changed = local.grade(&s, &pos, &h);
                assert!(!changed.is_empty());
                let mut whole = base.clone();
                whole.grade(&s, &pos, &h);
                for v in 0..whole.height.len() {
                    assert!(
                        (whole.height[v] - local.height[v]).abs() < 1e-4,
                        "seed {seed}: point {v} graded {} locally, {} in full",
                        local.height[v],
                        whole.height[v]
                    );
                }
            }
        }
    }

    #[test]
    fn streets_run_on_the_graded_ground() {
        // Along every street's centre line, away from water, the ground is
        // at the street's surface: nothing to dig or fill under it, but for
        // the grid's flat triangles across the curve where a street eases
        // into a level junction.
        let t = hills();
        let (pos, h, s) = streets(&t, 1);
        let mut g = GradedGround::new(&t);
        g.grade(&s, &pos, &h);
        let levels = StreetLevels::new(&s, &pos, &h);
        let mut worst = 0f32;
        for st in &s {
            let (a, b) = (pos[st.a as usize], pos[st.b as usize]);
            for k in 0..=20 {
                let f = k as f32 / 20.0;
                let p = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
                if t.depth_at(p) > 0.0 {
                    continue;
                }
                let (street, _) = levels.nearest(p, 30.0).expect("a street here");
                worst = worst.max((g.height_at(p) - street).abs());
            }
        }
        assert!(
            worst < 0.5,
            "the ground strays {worst:.2} m from a street's surface"
        );
        // And the natural ground stays as it was away from every street.
        let far = [1400.0, 1400.0];
        assert!(levels.nearest(far, 60.0).is_none());
        assert_eq!(g.height_at(far), {
            let mut n = g.clone();
            n.height = n.natural.clone();
            n.height_at(far)
        });
    }
}
