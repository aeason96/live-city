//! Where a station stands. A station is a building beside its street: a
//! bus station's bays and canopy, a tram station's platform and siding, a
//! subway station's ticket hall. It needs a straight stretch of street long
//! enough for it, clear of junctions, other streets and other stations,
//! on dry land. The player points at a street; the station goes on the
//! side of the street they point at, facing along it, at the nearest spot
//! where it fits, and the street gets a node there for its stop. The lots
//! under it are not built on.

use crate::editor::street_modes;
use crate::{City, Station, StreetKind};
use lc_network::NodeId;
use lc_transit::Vehicle;

/// How far from a street a pointer still picks it, metres from its centre
/// line: about as far out as a station reaches.
pub const STATION_REACH_M: f32 = 45.0;
/// Room left clear before a junction: the crossing and its corners, past
/// the widest street there, metres.
const JUNCTION_CLEAR_M: f32 = 5.0;
/// Room left clear before a bend in the street, metres.
const BEND_CLEAR_M: f32 = 2.0;
/// Streets meeting at less than this angle (degrees) are one straight
/// stretch to stand along.
const STRAIGHT_DEG: f32 = 8.0;
/// Spots along a street tried for a station, this far apart, metres.
const SPOT_STEP_M: f32 = 1.0;
/// Beyond the kerb, other streets' sidewalks: a station keeps off them, metres.
const SIDEWALK_M: f32 = 2.0;

/// The ground a station takes, in its own frame: from `behind` metres back
/// along the street from its stop to `ahead` past it, and from the kerb
/// `depth` metres out. The viewer's models (viewer/src/stations.ts) fit in
/// it: a bus station's three bays and canopy reach back 40 m, a tram
/// station's platform and siding 47 m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub behind: f32,
    pub ahead: f32,
    pub depth: f32,
}

pub fn station_extent(vehicle: Vehicle) -> Extent {
    match vehicle {
        Vehicle::Bus => Extent {
            behind: 40.0,
            ahead: 6.0,
            depth: 18.0,
        },
        Vehicle::Tram => Extent {
            behind: 47.0,
            ahead: 4.0,
            depth: 10.0,
        },
        Vehicle::Metro | Vehicle::Rail => Extent {
            behind: 16.0,
            ahead: 16.0,
            depth: 22.0,
        },
    }
}

/// Which way a station placed beside its street faces: `dir` is the way
/// its line leaves along the street (a unit vector); it stands on the
/// right of that way, `kerb_m` out from the centre line.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Siting {
    pub dir: [f32; 2],
    pub kerb_m: f32,
}

/// Where a station pointed at would stand, and whether it fits there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Site {
    /// Its stop, on the street's centre line.
    pub at: [f32; 2],
    pub siting: Siting,
    /// The ground it takes: front start, front end, back end, back start.
    pub footprint: [[f32; 2]; 4],
    /// False if no spot on that stretch of street fits it: too short, or
    /// everywhere it would run into another street or station, or into
    /// water. Where it fits, it is at the spot nearest the pointer.
    pub fits: bool,
}

/// Corners of the ground a station takes, with its stop at `at`.
pub fn footprint(at: [f32; 2], siting: Siting, e: Extent) -> [[f32; 2]; 4] {
    let [dx, dy] = siting.dir;
    // Right of the way it faces.
    let (rx, ry) = (dy, -dx);
    let pt = |along: f32, out: f32| [at[0] + dx * along + rx * out, at[1] + dy * along + ry * out];
    let (k0, k1) = (siting.kerb_m, siting.kerb_m + e.depth);
    [
        pt(-e.behind, k0),
        pt(e.ahead, k0),
        pt(e.ahead, k1),
        pt(-e.behind, k1),
    ]
}

/// Whether two convex quadrilaterals overlap by more than a sliver
/// (separating axes; touching edges do not count).
pub fn quads_overlap(a: &[[f32; 2]; 4], b: &[[f32; 2]; 4]) -> bool {
    const SLIVER_M: f32 = 0.05;
    for quad in [a, b] {
        for i in 0..4 {
            let (p, q) = (quad[i], quad[(i + 1) % 4]);
            let len = (q[0] - p[0]).hypot(q[1] - p[1]);
            if len < 1e-6 {
                continue;
            }
            let n = [-(q[1] - p[1]) / len, (q[0] - p[0]) / len];
            let span = |c: &[[f32; 2]; 4]| {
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

/// The paved band of a street from `p` to `q`, `half` metres each side.
fn band(p: [f32; 2], q: [f32; 2], half: f32) -> [[f32; 2]; 4] {
    let len = (q[0] - p[0]).hypot(q[1] - p[1]).max(1e-6);
    let (nx, ny) = (-(q[1] - p[1]) / len * half, (q[0] - p[0]) / len * half);
    [
        [p[0] + nx, p[1] + ny],
        [q[0] + nx, q[1] + ny],
        [q[0] - nx, q[1] - ny],
        [p[0] - nx, p[1] - ny],
    ]
}

/// A street of the map, once per pair of nodes.
#[derive(Clone, Copy)]
struct Seg {
    a: NodeId,
    b: NodeId,
    kind: StreetKind,
    usable: bool,
}

impl City {
    fn segments(&self, vehicle: Vehicle) -> Vec<Seg> {
        let g = &self.network;
        let uses = street_modes(vehicle);
        let mut out = Vec::new();
        for a in 0..g.node_count() as NodeId {
            for e in g.out_edges(a) {
                let kind = StreetKind::of_edge(e);
                if a < e.to && kind != StreetKind::Removed {
                    let usable = uses.is_none_or(|m| e.modes.intersects(m));
                    out.push(Seg {
                        a,
                        b: e.to,
                        kind,
                        usable,
                    });
                }
            }
        }
        out
    }

    /// Where a station for `vehicle` would stand if the player pointed at
    /// `p`: beside the nearest street it can use within
    /// [`STATION_REACH_M`], on the side of `p`, facing along the street, at
    /// the spot nearest `p` where it fits. `None` if no such street is
    /// near. See [`Site::fits`].
    pub fn station_site(&self, p: [f32; 2], vehicle: Vehicle) -> Option<Site> {
        let pos = self.network.positions();
        let segs = self.segments(vehicle);
        let proj = |s: &Seg| {
            let (a, b) = (pos[s.a as usize], pos[s.b as usize]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = (dx * dx + dy * dy).max(1e-9);
            let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
            let q = [a[0] + t * dx, a[1] + t * dy];
            (p[0] - q[0]).hypot(p[1] - q[1])
        };
        let host = segs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.usable)
            .map(|(i, s)| (i, proj(s)))
            .filter(|&(_, d)| d <= STATION_REACH_M)
            .min_by(|x, y| x.1.total_cmp(&y.1).then(x.0.cmp(&y.0)))?
            .0;
        let s = segs[host];
        // Facing so that `p` is on its right.
        let (pa, pb) = (pos[s.a as usize], pos[s.b as usize]);
        let len = (pb[0] - pa[0]).hypot(pb[1] - pa[1]).max(1e-6);
        let mut dir = [(pb[0] - pa[0]) / len, (pb[1] - pa[1]) / len];
        let (mut back, mut front) = (s.a, s.b);
        if (p[0] - pa[0]) * dir[1] - (p[1] - pa[1]) * dir[0] < 0.0 {
            dir = [-dir[0], -dir[1]];
            std::mem::swap(&mut back, &mut front);
        }
        // Streets at each node of the map.
        let mut at_node: Vec<Vec<usize>> = vec![Vec::new(); pos.len()];
        for (i, s) in segs.iter().enumerate() {
            at_node[s.a as usize].push(i);
            at_node[s.b as usize].push(i);
        }
        let origin = pos[back as usize];
        let along = |q: [f32; 2]| (q[0] - origin[0]) * dir[0] + (q[1] - origin[1]) * dir[1];
        // The straight stretch: on through nodes where it carries straight on.
        let cos_straight = STRAIGHT_DEG.to_radians().cos();
        let mut run = vec![host];
        let mut ends = [back, front];
        for (k, sign) in [(0usize, -1.0f32), (1, 1.0)] {
            loop {
                let n = ends[k];
                let others: Vec<usize> = at_node[n as usize]
                    .iter()
                    .copied()
                    .filter(|i| !run.contains(i))
                    .collect();
                if others.len() != 1 {
                    break;
                }
                let o = segs[others[0]];
                let m = if o.a == n { o.b } else { o.a };
                let (pn, pm) = (pos[n as usize], pos[m as usize]);
                let l = (pm[0] - pn[0]).hypot(pm[1] - pn[1]).max(1e-6);
                let cos = sign * ((pm[0] - pn[0]) * dir[0] + (pm[1] - pn[1]) * dir[1]) / l;
                if o.kind != s.kind || !o.usable || cos < cos_straight {
                    break;
                }
                run.push(others[0]);
                ends[k] = m;
            }
        }
        let clear = |n: NodeId| {
            let streets = &at_node[n as usize];
            match streets.len() {
                0 | 1 => 0.0,
                2 => BEND_CLEAR_M,
                _ => {
                    streets
                        .iter()
                        .map(|&i| segs[i].kind.carriageway_m() / 2.0)
                        .fold(0.0, f32::max)
                        + JUNCTION_CLEAR_M
                }
            }
        };
        let e = station_extent(vehicle);
        let (s_lo, s_hi) = (along(pos[ends[0] as usize]), along(pos[ends[1] as usize]));
        let (lo, hi) = (
            s_lo + clear(ends[0]) + e.behind,
            s_hi - clear(ends[1]) - e.ahead,
        );
        let want = along(p);
        let siting = Siting {
            dir,
            kerb_m: s.kind.carriageway_m() / 2.0,
        };
        let place = |x: f32| {
            let at = [origin[0] + dir[0] * x, origin[1] + dir[1] * x];
            (at, footprint(at, siting, e))
        };
        // What it might run into anywhere along the stretch: other
        // streets' paved bands and other stations, near enough to matter.
        let reach = {
            let (a, b) = (
                place(s_lo.min(want) - e.behind).1,
                place(s_hi.max(want) + e.ahead).1,
            );
            let pts = a.iter().chain(b.iter());
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in pts {
                (x0, y0, x1, y1) = (x0.min(p[0]), y0.min(p[1]), x1.max(p[0]), y1.max(p[1]));
            }
            [x0, y0, x1, y1]
        };
        let near = |q: &[[f32; 2]; 4]| {
            let (qx0, qx1) = q
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[0]), h.max(p[0])));
            let (qy0, qy1) = q
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[1]), h.max(p[1])));
            qx0 <= reach[2] + 1.0
                && qx1 >= reach[0] - 1.0
                && qy0 <= reach[3] + 1.0
                && qy1 >= reach[1] - 1.0
        };
        let obstacles: Vec<[[f32; 2]; 4]> = segs
            .iter()
            .enumerate()
            .filter(|(i, _)| !run.contains(i))
            .map(|(_, o)| {
                band(
                    pos[o.a as usize],
                    pos[o.b as usize],
                    o.kind.carriageway_m() / 2.0 + SIDEWALK_M,
                )
            })
            .chain(
                self.stations
                    .iter()
                    .filter_map(|st| self.station_footprint(st)),
            )
            .filter(|q| near(q))
            .collect();
        // Clear of every other street, every other station and the water.
        let clear_at = |fp: &[[f32; 2]; 4]| {
            !obstacles.iter().any(|q| quads_overlap(fp, q))
                && self.terrain.as_ref().is_none_or(|t| {
                    let mid = [(fp[0][0] + fp[2][0]) / 2.0, (fp[0][1] + fp[2][1]) / 2.0];
                    !fp.iter().copied().chain([mid]).any(|c| t.is_water(c))
                })
        };
        // Spots along the stretch where its length fits, nearest the
        // pointer first: every metre, or with no map to add a node to,
        // only the stretch's own nodes.
        let mut spots: Vec<f32> = if lo > hi {
            Vec::new()
        } else if self.street_map.is_some() {
            let first = want.clamp(lo, hi);
            let steps = ((hi - lo) / SPOT_STEP_M).ceil() as usize;
            std::iter::once(first)
                .chain((0..=steps).map(|k| (lo + k as f32 * SPOT_STEP_M).min(hi)))
                .collect()
        } else {
            run.iter()
                .flat_map(|&i| [segs[i].a, segs[i].b])
                .map(|n| along(pos[n as usize]))
                .filter(|&x| x >= lo && x <= hi)
                .collect()
        };
        spots.sort_by(|x, y| (x - want).abs().total_cmp(&(y - want).abs()));
        let found = spots.into_iter().map(place).find(|(_, fp)| clear_at(fp));
        // Nowhere: show it where pointed, as far as the stretch allows.
        let ((at, fp), fits) = match found {
            Some(f) => (f, true),
            None => (
                place(if lo <= hi {
                    want.clamp(lo, hi)
                } else {
                    want.clamp(s_lo, s_hi)
                }),
                false,
            ),
        };
        Some(Site {
            at,
            siting,
            footprint: fp,
            fits,
        })
    }

    /// The ground station `st` takes. A station placed before stations
    /// were sited faces along the first street at its node, as the viewer
    /// draws it. `None` if it has no street.
    pub fn station_footprint(&self, st: &Station) -> Option<[[f32; 2]; 4]> {
        let pos = self.network.positions();
        let at = *pos.get(st.node as usize)?;
        let siting = match st.siting {
            Some(s) => s,
            None => {
                let e = self
                    .network
                    .out_edges(st.node)
                    .iter()
                    .find(|e| StreetKind::of_edge(e) != StreetKind::Removed)?;
                let q = pos[e.to as usize];
                let len = (q[0] - at[0]).hypot(q[1] - at[1]).max(1e-6);
                Siting {
                    dir: [(q[0] - at[0]) / len, (q[1] - at[1]) / len],
                    kerb_m: StreetKind::of_edge(e).carriageway_m() / 2.0,
                }
            }
        };
        Some(footprint(at, siting, station_extent(st.vehicle)))
    }

    /// Ground taken by stations placed beside their streets, kept clear of
    /// lots (see [`City::lay_out_lots`]).
    pub(crate) fn sited_station_footprints(&self) -> Vec<[[f32; 2]; 4]> {
        self.stations
            .iter()
            .filter(|st| st.siting.is_some())
            .filter_map(|st| self.station_footprint(st))
            .collect()
    }

    /// Places a station for `vehicle` where the player pointed (see
    /// [`City::station_site`]), with a node on the street for its stop,
    /// and clears the lots under it. Returns its index, or `None` if it
    /// does not fit there. One undo step.
    pub fn place_station_at(&mut self, p: [f32; 2], vehicle: Vehicle) -> Option<usize> {
        let site = self.station_site(p, vehicle).filter(|s| s.fits)?;
        self.snapshot();
        let node = match self.street_map.as_mut() {
            Some(map) => map.node_on_street(site.at, 1.0),
            None => {
                let pos = self.network.positions();
                (0..pos.len())
                    .find(|&i| (pos[i][0] - site.at[0]).hypot(pos[i][1] - site.at[1]) < 0.5)
                    .map(|i| i as NodeId)
            }
        };
        let Some(node) = node else {
            self.history.pop();
            return None;
        };
        self.stations.push(Station {
            node,
            vehicle,
            siting: Some(site.siting),
        });
        self.rebuild_network();
        Some(self.stations.len() - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StreetKind;

    /// A straight local street 300 m long running east with a cross
    /// street at x = 150, on a blank map.
    fn street() -> City {
        let mut city = City::blank(3, 100);
        city.draw_street([0.0, 0.0], [300.0, 0.0], StreetKind::Local);
        city.draw_street([150.0, -150.0], [150.0, 150.0], StreetKind::Local);
        city
    }

    #[test]
    fn a_station_faces_along_the_street_on_the_side_pointed_at() {
        let city = street();
        let s = city
            .station_site([60.0, -10.0], Vehicle::Bus)
            .expect("a street near");
        assert!(s.fits);
        // South of an eastward street is its right: it faces east.
        assert!((s.siting.dir[0] - 1.0).abs() < 1e-4, "{:?}", s.siting);
        assert!(
            s.at[1].abs() < 1e-3 && (s.at[0] - 60.0).abs() < 1e-3,
            "{:?}",
            s.at
        );
        assert!(
            s.footprint.iter().all(|c| c[1] <= -4.0 + 1e-3),
            "beside the street, past the kerb: {:?}",
            s.footprint
        );
        // North: faces west, on the north side.
        let n = city.station_site([60.0, 10.0], Vehicle::Bus).unwrap();
        assert!((n.siting.dir[0] + 1.0).abs() < 1e-4);
        assert!(n.footprint.iter().all(|c| c[1] >= 4.0 - 1e-3));
        assert!(
            city.station_site([60.0, 80.0], Vehicle::Bus).is_none(),
            "too far from any street"
        );
    }

    #[test]
    fn a_station_slides_clear_of_junctions_and_street_ends() {
        let city = street();
        let e = station_extent(Vehicle::Bus);
        // Nearer the east-west street than the cross street.
        for x in [0.0, 5.0, 140.0, 145.0, 155.0, 160.0, 299.0] {
            let s = city.station_site([x, -4.5], Vehicle::Bus).unwrap();
            assert!(
                (s.siting.dir[0] - 1.0).abs() < 1e-4,
                "along the street at {x}"
            );
            assert!(s.fits, "at {x}");
            let (x0, x1) = (s.at[0] - e.behind, s.at[0] + e.ahead);
            assert!(
                x0 >= -1e-3 && x1 <= 300.0 + 1e-3,
                "on the street: {x0}..{x1}"
            );
            assert!(
                x1 <= 150.0 - 4.0 - 4.0 || x0 >= 150.0 + 4.0 + 4.0,
                "clear of the junction: {x0}..{x1}"
            );
        }
        // A street shorter than a station has no room for one.
        let mut short = City::blank(3, 100);
        short.draw_street([0.0, 0.0], [30.0, 0.0], StreetKind::Local);
        assert!(
            !short
                .station_site([15.0, -10.0], Vehicle::Bus)
                .unwrap()
                .fits
        );
    }

    #[test]
    fn stations_never_overlap_and_lots_keep_off_them() {
        let mut city = street();
        let lots_before = city.land.parcels.len();
        let i = city
            .place_station_at([60.0, -10.0], Vehicle::Bus)
            .expect("placed");
        let st = city.stations[i];
        assert!(st.siting.is_some());
        let fp = city.station_footprint(&st).unwrap();
        // Its stop is a node of the street, where the site said.
        assert!((city.network.positions()[st.node as usize][0] - 60.0).abs() < 1e-3);
        // A second one pointed at the same spot moves along to where it
        // fits, clear of the first.
        let next = city.station_site([60.0, -10.0], Vehicle::Tram).unwrap();
        assert!(
            next.fits && !quads_overlap(&next.footprint, &fp),
            "{:?}",
            next.at
        );
        // On a 100 m street with one in the middle there is no room for another.
        let mut tight = City::blank(3, 100);
        tight.draw_street([0.0, 0.0], [100.0, 0.0], StreetKind::Local);
        tight.place_station_at([50.0, -10.0], Vehicle::Bus).unwrap();
        let none = tight.station_site([20.0, -10.0], Vehicle::Bus).unwrap();
        assert!(!none.fits, "{:?}", none.at);
        assert!(
            city.place_station_at([60.0, 10.0], Vehicle::Tram).is_some(),
            "across the street there is room"
        );
        for lot in &city.land.parcels {
            if lot.depth_m > 0.0 {
                assert!(
                    !quads_overlap(&lot.corners(), &fp),
                    "a lot under the station"
                );
            }
        }
        assert!(city.land.parcels.len() <= lots_before + 4);
        // Undo takes the stations back and the lots return.
        assert!(city.undo() && city.undo());
        assert!(city.stations.is_empty());
        assert!(city
            .land
            .parcels
            .iter()
            .any(|l| l.depth_m > 0.0 && quads_overlap(&l.corners(), &fp)));
    }

    #[test]
    fn quads_overlap_matches_a_point_grid() {
        let mut rng = lc_network::rng::Rng::new(9);
        let mut r = || rng.unit_f64() as f32;
        let quad = |r: &mut dyn FnMut() -> f32| {
            let (cx, cy, a) = (r() * 40.0, r() * 40.0, r() * 6.3);
            let (w, h) = (2.0 + r() * 20.0, 2.0 + r() * 20.0);
            let (c, s) = (a.cos(), a.sin());
            let pt = |u: f32, v: f32| [cx + u * c - v * s, cy + u * s + v * c];
            [pt(0.0, 0.0), pt(w, 0.0), pt(w, h), pt(0.0, h)]
        };
        let inside = |q: &[[f32; 2]; 4], p: [f32; 2]| {
            (0..4).all(|i| {
                let (a, b) = (q[i], q[(i + 1) % 4]);
                (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= 0.0
            })
        };
        for _ in 0..300 {
            let (a, b) = (quad(&mut r), quad(&mut r));
            // A shared point on a fine grid means they overlap; the test
            // only asserts the clear cases either way.
            let mut shared = 0;
            for i in 0..200 {
                for j in 0..200 {
                    let p = [i as f32 * 0.4 - 10.0, j as f32 * 0.4 - 10.0];
                    if inside(&a, p) && inside(&b, p) {
                        shared += 1;
                    }
                }
            }
            if shared >= 3 {
                assert!(quads_overlap(&a, &b), "{a:?} {b:?}");
            }
            if !quads_overlap(&a, &b) {
                assert_eq!(shared, 0, "{a:?} {b:?}");
            }
        }
    }
}
