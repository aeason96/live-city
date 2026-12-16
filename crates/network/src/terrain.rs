//! The land a city is built on: ground height, lakes and rivers.
//!
//! Terrain is a regular grid of ground heights (metres above an arbitrary
//! datum) with a water depth per grid point: zero on dry land, positive in
//! lakes, the sea and rivers. Values between grid points are bilinear.
//!
//! [`Terrain::generate`] makes land from a seed and a [`Landform`]: hills
//! from layered value noise, lakes and the sea by filling everything below
//! a water table, and rivers that meander from one edge to the other and
//! carve their valley as they go. Rivers always run downhill.
//!
//! The rest of the simulation reads terrain through a few questions: how
//! high is the ground here, is it water, how steep is it, and how high a
//! street at a point stands (on a bridge deck over water). Generation is
//! deterministic: the same seed and landform give the same land.

use crate::rng::Rng;

/// A bridge deck stands this far above the water, metres.
pub const BRIDGE_CLEARANCE_M: f32 = 6.0;
/// Water shallower than this counts as dry land (a wet meadow), metres.
pub const WET_M: f32 = 0.05;

/// The kind of land to generate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Landform {
    /// Flat and dry everywhere: the classic blank map.
    Flat,
    /// Gentle rolling hills, with a few ponds in the hollows.
    Hills,
    /// A broad river winding across gently sloping land.
    RiverValley,
    /// Low hills dotted with lakes.
    Lakes,
    /// Steep ridges and valleys, a mountain stream and tarns.
    Highlands,
    /// Land sloping down to the sea along one side.
    Coast,
}

impl Landform {
    pub const ALL: [Landform; 6] = [
        Landform::Flat,
        Landform::Hills,
        Landform::RiverValley,
        Landform::Lakes,
        Landform::Highlands,
        Landform::Coast,
    ];

    /// How this landform is generated.
    pub fn params(self) -> TerrainParams {
        let base = TerrainParams {
            relief_m: 0.0,
            feature_m: 1_800.0,
            ridged: false,
            water_share: 0.0,
            rivers: 0,
            river_width_m: 0.0,
            coast: false,
        };
        match self {
            Landform::Flat => base,
            Landform::Hills => TerrainParams {
                relief_m: 110.0,
                water_share: 0.03,
                ..base
            },
            Landform::RiverValley => TerrainParams {
                relief_m: 80.0,
                feature_m: 2_400.0,
                rivers: 1,
                river_width_m: 80.0,
                ..base
            },
            Landform::Lakes => TerrainParams {
                relief_m: 60.0,
                feature_m: 1_300.0,
                water_share: 0.16,
                ..base
            },
            Landform::Highlands => TerrainParams {
                relief_m: 220.0,
                feature_m: 2_200.0,
                ridged: true,
                water_share: 0.04,
                rivers: 1,
                river_width_m: 30.0,
                ..base
            },
            Landform::Coast => TerrainParams {
                relief_m: 60.0,
                feature_m: 2_000.0,
                water_share: 0.22,
                rivers: 1,
                river_width_m: 45.0,
                coast: true,
                ..base
            },
        }
    }
}

/// Knobs of the terrain generator.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TerrainParams {
    /// Height difference between the lowest and highest ground, about.
    pub relief_m: f32,
    /// Size of the largest hills, metres from crest to crest.
    pub feature_m: f32,
    /// Sharp ridges and V-shaped valleys instead of rounded hills.
    pub ridged: bool,
    /// Share of the land below the water table: lakes, or the sea.
    pub water_share: f32,
    /// Rivers crossing the map.
    pub rivers: u32,
    pub river_width_m: f32,
    /// Tilt the land so the low ground, and so the water, lies along one
    /// side: a coastline.
    pub coast: bool,
}

/// Ground heights and water depths on a regular grid.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Terrain {
    /// Position of grid point (0, 0), metres (x east, y north).
    pub origin: [f32; 2],
    /// Spacing of grid points, metres.
    pub cell_m: f32,
    /// Grid points along x and along y.
    pub nx: usize,
    pub ny: usize,
    /// Ground height (the bed, under water) per grid point, row by row
    /// (`i + j * nx`), metres.
    #[serde(default)]
    pub ground: Vec<f32>,
    /// Water depth per grid point, metres; zero on dry land.
    #[serde(default)]
    pub water: Vec<f32>,
    /// How the land was generated, when it came from [`Terrain::generate`]:
    /// enough to make it again, so a layout file names the land instead
    /// of listing every height. `None` for hand-made land.
    #[serde(default)]
    pub source: Option<TerrainSource>,
}

/// The inputs of [`Terrain::generate`] besides the grid.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TerrainSource {
    pub seed: u64,
    pub landform: Landform,
    /// Side of the square generated, metres. Zero in files written before
    /// it was recorded: then `(nx - 1) * cell_m`.
    #[serde(default)]
    pub size_m: f32,
}

impl Terrain {
    /// The same land again, from [`Terrain::source`]; `None` for land made
    /// by hand.
    pub fn regenerate(&self) -> Option<Terrain> {
        let s = self.source?;
        let size = if s.size_m > 0.0 {
            s.size_m
        } else {
            (self.nx - 1) as f32 * self.cell_m
        };
        Some(Terrain::generate(
            s.seed,
            s.landform,
            self.origin,
            size,
            self.cell_m,
        ))
    }
}

impl Terrain {
    /// The same land on a grid `factor` times finer, from
    /// [`Terrain::source`], for drawing: shores and the tops of river
    /// banks fall between the coarse grid's points, and only a finer grid
    /// shows them as smooth curves rather than steps. `None` for land made
    /// by hand.
    pub fn refined(&self, factor: u32) -> Option<Terrain> {
        let s = self.source?;
        let size = if s.size_m > 0.0 {
            s.size_m
        } else {
            (self.nx - 1) as f32 * self.cell_m
        };
        Some(Terrain::generate(
            s.seed,
            s.landform,
            self.origin,
            size,
            self.cell_m / factor.max(1) as f32,
        ))
    }

    /// Flat dry land covering `size_m` square from `origin`.
    pub fn flat(origin: [f32; 2], size_m: f32, cell_m: f32) -> Terrain {
        let n = (size_m / cell_m).ceil() as usize + 1;
        Terrain {
            origin,
            cell_m,
            nx: n,
            ny: n,
            ground: vec![0.0; n * n],
            water: vec![0.0; n * n],
            source: None,
        }
    }

    /// Land shaped by `f`, which gives (ground height, water depth) at each
    /// grid point: for hand-made test landscapes.
    pub fn from_fn(
        origin: [f32; 2],
        size_m: f32,
        cell_m: f32,
        f: impl Fn([f32; 2]) -> (f32, f32),
    ) -> Terrain {
        let mut t = Terrain::flat(origin, size_m, cell_m);
        for j in 0..t.ny {
            for i in 0..t.nx {
                let (g, w) = f(t.point(i, j));
                t.ground[i + j * t.nx] = g;
                t.water[i + j * t.nx] = w.max(0.0);
            }
        }
        t
    }

    /// Generates land of `form` over a square of `size_m` from `origin`.
    pub fn generate(
        seed: u64,
        form: Landform,
        origin: [f32; 2],
        size_m: f32,
        cell_m: f32,
    ) -> Terrain {
        let mut t = Terrain::generate_with(seed, &form.params(), origin, size_m, cell_m);
        t.source = Some(TerrainSource {
            seed,
            landform: form,
            size_m,
        });
        t
    }

    pub fn generate_with(
        seed: u64,
        p: &TerrainParams,
        origin: [f32; 2],
        size_m: f32,
        cell_m: f32,
    ) -> Terrain {
        let mut t = Terrain::flat(origin, size_m, cell_m);
        if p.relief_m <= 0.0 && p.water_share <= 0.0 && p.rivers == 0 {
            return t;
        }
        let mut rng = Rng::new(seed ^ 0x7E44_A1B5_0C3D_2F19);
        let noise_seed = rng.next_u64();
        // Coast: the sea lies on one of four sides.
        let side = rng.below(4) as usize;
        let (nx, ny) = (t.nx, t.ny);
        for j in 0..ny {
            for i in 0..nx {
                let [x, y] = t.point(i, j);
                let mut h = fbm(noise_seed, x / p.feature_m, y / p.feature_m, 5);
                if p.ridged {
                    // Ridges where the noise crosses zero, sharpened.
                    h = 1.0 - 2.0 * h.abs();
                    h = h * h.abs();
                }
                let mut z = p.relief_m * (0.5 + 0.5 * h);
                if p.coast {
                    // 0 on the sea side, 1 on the far side.
                    let u = ((x - origin[0]) / size_m).clamp(0.0, 1.0);
                    let v = ((y - origin[1]) / size_m).clamp(0.0, 1.0);
                    let s = [u, 1.0 - u, v, 1.0 - v][side];
                    z += p.relief_m * 1.6 * (s - 0.35);
                }
                t.ground[i + j * nx] = z;
            }
        }
        if p.water_share > 0.0 {
            let mut sorted = t.ground.clone();
            sorted.sort_by(f32::total_cmp);
            let k = ((sorted.len() as f32 * p.water_share) as usize).min(sorted.len() - 1);
            let level = sorted[k];
            for idx in 0..t.ground.len() {
                if t.ground[idx] < level {
                    // Shores shelve: deepen the bed away from the edge.
                    let d = level - t.ground[idx];
                    t.water[idx] = d + d.min(4.0);
                    t.ground[idx] -= d.min(4.0);
                }
            }
        }
        for r in 0..p.rivers {
            let river_seed = rng.next_u64();
            let width = p.river_width_m * (1.0 - 0.25 * r as f32);
            t.carve_river(river_seed, width, size_m, p.relief_m);
        }
        t
    }

    /// Position of grid point (i, j), metres.
    pub fn point(&self, i: usize, j: usize) -> [f32; 2] {
        [
            self.origin[0] + i as f32 * self.cell_m,
            self.origin[1] + j as f32 * self.cell_m,
        ]
    }

    /// Bilinear sample of a per-point field at `p`; clamps to the edge.
    fn sample(&self, field: &[f32], p: [f32; 2]) -> f32 {
        let fx = ((p[0] - self.origin[0]) / self.cell_m).clamp(0.0, (self.nx - 1) as f32);
        let fy = ((p[1] - self.origin[1]) / self.cell_m).clamp(0.0, (self.ny - 1) as f32);
        let (i, j) = (
            (fx as usize).min(self.nx - 2),
            (fy as usize).min(self.ny - 2),
        );
        let (tx, ty) = (fx - i as f32, fy - j as f32);
        let at = |a: usize, b: usize| field[a + b * self.nx];
        let top = at(i, j) * (1.0 - tx) + at(i + 1, j) * tx;
        let bottom = at(i, j + 1) * (1.0 - tx) + at(i + 1, j + 1) * tx;
        top * (1.0 - ty) + bottom * ty
    }

    /// Ground (or lake bed) height at `p`, metres.
    pub fn ground_at(&self, p: [f32; 2]) -> f32 {
        self.sample(&self.ground, p)
    }

    /// Water depth at `p`, metres; zero on land.
    pub fn depth_at(&self, p: [f32; 2]) -> f32 {
        self.sample(&self.water, p).max(0.0)
    }

    pub fn is_water(&self, p: [f32; 2]) -> bool {
        self.depth_at(p) > WET_M
    }

    /// Height of the ground or the water surface at `p`, metres.
    pub fn surface_at(&self, p: [f32; 2]) -> f32 {
        self.ground_at(p) + self.depth_at(p)
    }

    /// Where a street at `p` runs: on the ground, or on a bridge deck
    /// [`BRIDGE_CLEARANCE_M`] over water. Metres.
    pub fn street_level_at(&self, p: [f32; 2]) -> f32 {
        if self.is_water(p) {
            self.surface_at(p) + BRIDGE_CLEARANCE_M
        } else {
            self.ground_at(p)
        }
    }

    /// Steepest slope of the ground at `p`, rise over run (0.1 = 10%).
    pub fn slope_at(&self, p: [f32; 2]) -> f32 {
        let d = self.cell_m * 0.5;
        let gx = self.ground_at([p[0] + d, p[1]]) - self.ground_at([p[0] - d, p[1]]);
        let gy = self.ground_at([p[0], p[1] + d]) - self.ground_at([p[0], p[1] - d]);
        gx.hypot(gy) / (2.0 * d)
    }

    /// Steepest slope between any two of `points`: how much a building
    /// standing on them must step or be dug in. Rise over run.
    pub fn grade_across(&self, points: &[[f32; 2]]) -> f32 {
        let h: Vec<f32> = points.iter().map(|&p| self.ground_at(p)).collect();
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

    /// Lowest and highest ground, and the share of grid points under water.
    pub fn summary(&self) -> (f32, f32, f32) {
        let lo = self.ground.iter().copied().fold(f32::MAX, f32::min);
        let hi = self.ground.iter().copied().fold(f32::MIN, f32::max);
        let wet = self.water.iter().filter(|&&d| d > WET_M).count();
        (lo, hi, wet as f32 / self.water.len().max(1) as f32)
    }

    /// Cuts a river from one edge of the map to the opposite edge. Its
    /// course meanders; its surface only ever falls downstream; its valley
    /// is carved down to just above the water.
    /// Returns the course and the water surface along it.
    fn carve_river(
        &mut self,
        seed: u64,
        width_m: f32,
        size_m: f32,
        relief_m: f32,
    ) -> (Vec<[f32; 2]>, Vec<f32>) {
        let mut rng = Rng::new(seed);
        let along_x = rng.below(2) == 0;
        let reverse = rng.below(2) == 0;
        // Cross the middle half of the map, so the river runs through town.
        let start = size_m * (0.25 + 0.5 * rng.unit_f64() as f32);
        let end = size_m * (0.25 + 0.5 * rng.unit_f64() as f32);
        let wiggle_seed = rng.next_u64();
        let amplitude = size_m * 0.09;
        let o = self.origin;
        let to_world = |s: f32, c: f32| -> [f32; 2] {
            if along_x {
                [o[0] + s, o[1] + c]
            } else {
                [o[0] + c, o[1] + s]
            }
        };
        // The course, one point every 20 m along the main axis.
        let steps = (size_m / 20.0).ceil() as usize;
        let mut course: Vec<[f32; 2]> = (0..=steps)
            .map(|k| {
                let s = size_m * k as f32 / steps as f32;
                let u = s / size_m;
                let c =
                    start + (end - start) * u + amplitude * fbm(wiggle_seed, u * 3.0, 0.5, 3) * 2.0;
                to_world(s, c)
            })
            .collect();
        if reverse {
            course.reverse();
        }
        // Water surface: just below the ground along the course, and never
        // rising downstream.
        let mut surface = Vec::with_capacity(course.len());
        let mut level = f32::MAX;
        for &p in &course {
            let h = self.ground_at(p) - 1.5;
            level = level.min(h);
            surface.push(level);
        }
        let half = width_m / 2.0;
        let depth = (width_m / 20.0).clamp(1.5, 4.0);
        // Valley sides rise from the banks; steeper in high country.
        let bank_slope = (0.04 + relief_m / 3_000.0).min(0.15);
        let reach = half + relief_m / bank_slope;
        for j in 0..self.ny {
            for i in 0..self.nx {
                let p = self.point(i, j);
                let Some((d, level)) = nearest_on(&course, &surface, p, reach) else {
                    continue;
                };
                let idx = i + j * self.nx;
                if d <= half {
                    // In the channel: a bed shaped like a shallow bowl.
                    let bed = level - depth * (1.0 - (d / half).powi(2)).max(0.2);
                    self.ground[idx] = self.ground[idx].min(bed);
                    let wet = level - self.ground[idx];
                    self.water[idx] = self.water[idx].max(wet);
                } else {
                    let bank = level + 1.0 + (d - half) * bank_slope;
                    if self.ground[idx] > bank {
                        self.ground[idx] = bank;
                    }
                }
            }
        }
        (course, surface)
    }
}

/// Distance from `p` to the polyline `course`, and the interpolated value
/// of `surface` (one per course point) at the nearest point, if within
/// `reach`.
fn nearest_on(course: &[[f32; 2]], surface: &[f32], p: [f32; 2], reach: f32) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32)> = None;
    let n = course.len().saturating_sub(1);
    if n == 0 {
        return None;
    }
    // A course runs steadily along one axis, so only the segments that
    // start within the quick-reject distance along that axis can pass it:
    // look at those alone, in the same order.
    let ax = usize::from((course[n][0] - course[0][0]).abs() < (course[n][1] - course[0][1]).abs());
    let (lo, hi) = (p[ax] - (reach + 40.0), p[ax] + (reach + 40.0));
    let starts = &course[..n];
    let (first, last) = if course[n][ax] >= course[0][ax] {
        (
            starts.partition_point(|q| q[ax] < lo),
            starts.partition_point(|q| q[ax] <= hi),
        )
    } else {
        (
            starts.partition_point(|q| q[ax] > hi),
            starts.partition_point(|q| q[ax] >= lo),
        )
    };
    for k in first..last.max(first) {
        let (a, b) = (course[k], course[k + 1]);
        // Quick reject: both ends far away.
        let da = (p[0] - a[0]).hypot(p[1] - a[1]);
        if da > reach + 40.0 {
            continue;
        }
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
        let d = (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy);
        if d <= reach && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, surface[k] + (surface[k + 1] - surface[k]) * t));
        }
    }
    best
}

/// A lattice value in [-1, 1] for integer point (i, j) of octave `o`.
fn lattice(seed: u64, i: i64, j: i64, o: u32) -> f32 {
    let key = seed
        ^ (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (j as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (o as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    (Rng::new(key).unit_f64() * 2.0 - 1.0) as f32
}

/// Smoothly interpolated value noise at (x, y), in [-1, 1].
fn value_noise(seed: u64, x: f32, y: f32, o: u32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (i, j) = (fx as i64, fy as i64);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (s(x - fx), s(y - fy));
    let a = lattice(seed, i, j, o);
    let b = lattice(seed, i + 1, j, o);
    let c = lattice(seed, i, j + 1, o);
    let d = lattice(seed, i + 1, j + 1, o);
    let top = a + (b - a) * tx;
    let bottom = c + (d - c) * tx;
    top + (bottom - top) * ty
}

/// Fractal noise: `octaves` layers of value noise, each twice as fine and
/// half as strong. Roughly in [-1, 1].
fn fbm(seed: u64, x: f32, y: f32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    for o in 0..octaves {
        sum += amp
            * value_noise(
                seed,
                x * freq + o as f32 * 17.3,
                y * freq - o as f32 * 9.1,
                o,
            );
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    sum / norm
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: f32 = 6_000.0;

    fn make(seed: u64, form: Landform) -> Terrain {
        Terrain::generate(seed, form, [0.0, 0.0], SIZE, 25.0)
    }

    #[test]
    fn flat_land_is_flat_and_dry() {
        let t = make(3, Landform::Flat);
        assert_eq!(t.summary(), (0.0, 0.0, 0.0));
        assert_eq!(t.slope_at([1000.0, 1000.0]), 0.0);
        assert!(!t.is_water([10.0, 10.0]));
    }

    #[test]
    fn generation_is_deterministic_and_seeded() {
        for form in Landform::ALL {
            assert_eq!(make(9, form), make(9, form), "{form:?}");
        }
        assert_ne!(make(9, Landform::Hills), make(10, Landform::Hills));
    }

    #[test]
    fn landforms_have_their_character() {
        for seed in 1..4 {
            let (lo, hi, wet) = make(seed, Landform::Hills).summary();
            assert!(hi - lo > 30.0 && wet < 0.08, "hills {lo} {hi} {wet}");
            let (_, _, wet) = make(seed, Landform::Lakes).summary();
            assert!(wet > 0.1 && wet < 0.3, "lakes {wet}");
            let (lo, hi, _) = make(seed, Landform::Highlands).summary();
            assert!(hi - lo > 100.0, "highlands {lo} {hi}");
            let (_, _, wet) = make(seed, Landform::RiverValley).summary();
            assert!(wet > 0.005 && wet < 0.05, "river {wet}");
            let (_, _, wet) = make(seed, Landform::Coast).summary();
            assert!(wet > 0.15, "coast {wet}");
        }
    }

    #[test]
    fn rivers_run_edge_to_edge_and_downhill() {
        for seed in 1..6 {
            let mut t = make(seed, Landform::Hills);
            let (course, surface) = t.carve_river(seed, 60.0, SIZE, 70.0);
            // From one edge of the map to the opposite one.
            let (a, b) = (course[0], course[course.len() - 1]);
            assert!((a[0] - b[0]).abs() == SIZE || (a[1] - b[1]).abs() == SIZE);
            // Water never flows uphill, and the channel holds water all
            // the way.
            assert!(surface.windows(2).all(|w| w[1] <= w[0]), "seed {seed}");
            for (k, &p) in course.iter().enumerate() {
                assert!(t.is_water(p), "seed {seed}: dry at {p:?}");
                assert!((t.surface_at(p) - surface[k]).abs() < 2.0 || t.depth_at(p) > 4.0);
            }
        }
    }

    /// `nearest_on` checking every segment: the oracle for its windowed search.
    fn nearest_on_every_segment(
        course: &[[f32; 2]],
        surface: &[f32],
        p: [f32; 2],
        reach: f32,
    ) -> Option<(f32, f32)> {
        let mut best: Option<(f32, f32)> = None;
        for k in 0..course.len().saturating_sub(1) {
            let (a, b) = (course[k], course[k + 1]);
            if (p[0] - a[0]).hypot(p[1] - a[1]) > reach + 40.0 {
                continue;
            }
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = (dx * dx + dy * dy).max(1e-6);
            let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
            let d = (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy);
            if d <= reach && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, surface[k] + (surface[k + 1] - surface[k]) * t));
            }
        }
        best
    }

    #[test]
    fn nearest_on_matches_checking_every_segment() {
        let mut rng = Rng::new(9);
        for seed in 0..8 {
            let mut t = Terrain::flat([0.0, 0.0], SIZE, 25.0);
            let (course, surface) = t.carve_river(seed, 60.0, SIZE, 70.0);
            for _ in 0..2_000 {
                let p = [rng.unit_f64() as f32 * SIZE, rng.unit_f64() as f32 * SIZE];
                let reach = 10.0 + rng.unit_f64() as f32 * 600.0;
                assert_eq!(
                    nearest_on(&course, &surface, p, reach),
                    nearest_on_every_segment(&course, &surface, p, reach)
                );
            }
        }
    }

    #[test]
    fn refined_land_is_the_same_land_on_a_finer_grid() {
        for form in [
            Landform::Hills,
            Landform::RiverValley,
            Landform::Highlands,
            Landform::Coast,
        ] {
            let t = make(5, form);
            let fine = t.refined(2).expect("generated land can be refined");
            assert_eq!(fine.origin, t.origin);
            assert_eq!(fine.cell_m, t.cell_m / 2.0);
            assert_eq!(fine.nx, 2 * (t.nx - 1) + 1);
            // Away from water the same hills, point for point.
            let mut same = 0;
            let mut dry = 0;
            for j in 0..t.ny {
                for i in 0..t.nx {
                    let idx = i + j * t.nx;
                    if t.water[idx] > 0.0 {
                        continue;
                    }
                    let fine_idx = 2 * i + 2 * j * fine.nx;
                    if fine.water[fine_idx] > 0.0 {
                        continue;
                    }
                    dry += 1;
                    if (fine.ground[fine_idx] - t.ground[idx]).abs() < 0.5 {
                        same += 1;
                    }
                }
            }
            assert!(same as f32 > 0.98 * dry as f32, "{form:?}: {same} of {dry}");
        }
        assert!(Terrain::flat([0.0, 0.0], 100.0, 25.0).refined(2).is_none());
    }

    #[test]
    fn bridges_stand_over_water_and_slopes_are_measured() {
        let t = make(2, Landform::Lakes);
        let wet = (0..t.water.len()).find(|&i| t.water[i] > 1.0).unwrap();
        let p = t.point(wet % t.nx, wet / t.nx);
        assert!(t.is_water(p));
        let deck = t.street_level_at(p);
        assert!((deck - (t.surface_at(p) + BRIDGE_CLEARANCE_M)).abs() < 1e-3);
        let dry = (0..t.water.len()).find(|&i| t.water[i] == 0.0).unwrap();
        let q = t.point(dry % t.nx, dry / t.nx);
        assert_eq!(t.street_level_at(q), t.ground_at(q));

        // A plane rising 1 m in 10 m east: slope 0.1 everywhere.
        let mut tilt = Terrain::flat([0.0, 0.0], 1_000.0, 20.0);
        for j in 0..tilt.ny {
            for i in 0..tilt.nx {
                tilt.ground[i + j * tilt.nx] = tilt.point(i, j)[0] * 0.1;
            }
        }
        assert!((tilt.slope_at([500.0, 500.0]) - 0.1).abs() < 1e-4);
        let lot = [
            [100.0, 100.0],
            [114.0, 100.0],
            [114.0, 128.0],
            [100.0, 128.0],
        ];
        assert!((tilt.grade_across(&lot) - 0.1).abs() < 1e-4);
    }
}
