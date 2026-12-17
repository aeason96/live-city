//! The city's record of what stands on the ground (see
//! [`lc_land::ground`]): streets, stations, lots and park on open ground,
//! built from the city's own lists whenever a tool needs to know what a
//! new claim would run into. Also how park is painted on open ground
//! (see [`lc_land::open_park`]).

use crate::{street_sides, City};
use geo::MultiPolygon;
use lc_land::ground::{band, Claim, Ground, Holder, Quad};
use lc_land::open_park::{self, OpenPark};
use lc_land::Public;

/// Sides of the park brush's outline.
const BRUSH_SIDES: usize = 16;
/// Water is found under a brush on a grid this fine, metres.
const WATER_STEP_M: f32 = 2.5;

impl City {
    /// Everything on the ground now, in one index.
    pub fn ground(&self) -> Ground {
        self.ground_with(true)
    }

    /// [`City::ground`], with or without the streets (a station finds
    /// its way along streets by itself).
    pub(crate) fn ground_with(&self, streets: bool) -> Ground {
        let mut g = Ground::new();
        if streets {
            let pos = self.network.positions();
            for (i, s) in street_sides(&self.network).iter().enumerate() {
                let q = band(pos[s.a as usize], pos[s.b as usize], s.setback_m);
                g.add(q, Holder::Street(i as u32), Claim::Street);
            }
        }
        for (i, st) in self.stations.iter().enumerate() {
            if let Some(fp) = self.station_footprint(st) {
                g.add(fp, Holder::Station(i as u32), Claim::Station);
            }
        }
        for (p, parcel) in self.land.parcels.iter().enumerate() {
            if parcel.depth_m > 0.0 {
                g.add(parcel.corners(), Holder::Lot(p as u32), self.lot_claim(p));
            }
        }
        for (i, park) in self.land.open_parks.iter().enumerate() {
            for [a, b, c] in park.triangles() {
                g.add([a, b, c, c], Holder::OpenPark(i as u32), Claim::Park);
            }
        }
        g
    }

    /// What lot `p` holds, for the rules of [`lc_land::ground::rule`].
    pub fn lot_claim(&self, p: usize) -> Claim {
        match self.land.public_use(p) {
            Some(Public::Park) => Claim::Park,
            Some(_) => Claim::Civic,
            None if self.land.occupant[p].is_some() => Claim::Built,
            None => Claim::Empty,
        }
    }

    /// The ground near `around` that park may not spread onto from
    /// open ground: streets (as far back as lots start), stations, lots
    /// (a lot becomes a park whole, see [`City::set_park`]) and water.
    fn not_open(&self, ground: &Ground, around: &Quad) -> MultiPolygon<f64> {
        let mut out: Vec<geo::Polygon<f64>> = ground
            .overlapping_shapes(around)
            .into_iter()
            .filter(|(h, _, _)| !matches!(h, Holder::OpenPark(_)))
            .map(|(_, _, q)| open_park::polygon(&q))
            .collect();
        if let Some(t) = &self.terrain {
            let xs = around.iter().map(|p| p[0]);
            let ys = around.iter().map(|p| p[1]);
            let (x0, x1) = (
                xs.clone().fold(f32::MAX, f32::min),
                xs.fold(f32::MIN, f32::max),
            );
            let (y0, y1) = (
                ys.clone().fold(f32::MAX, f32::min),
                ys.fold(f32::MIN, f32::max),
            );
            let s = WATER_STEP_M;
            let mut y = (y0 / s).floor() * s;
            while y < y1 {
                let mut x = (x0 / s).floor() * s;
                while x < x1 {
                    if t.is_water([x + s / 2.0, y + s / 2.0]) {
                        out.push(open_park::polygon(&[
                            [x, y],
                            [x + s, y],
                            [x + s, y + s],
                            [x, y + s],
                        ]));
                    }
                    x += s;
                }
                y += s;
            }
        }
        open_park::union_all(out)
    }

    /// Paints park on the open ground within `radius_m` of (x, y) (a
    /// round brush), or clears park there (`on` false): how a park
    /// reaches past the lots along its street, or fills land no lot covers
    /// (a block's empty middle). New park stays off every street, lot,
    /// station and the water, its edge running exactly along theirs, and
    /// joins any park it touches. Returns how much open-ground park
    /// changed, m².
    pub fn paint_open_park(&mut self, x: f32, y: f32, radius_m: f32, on: bool) -> f32 {
        let brush = MultiPolygon::new(vec![open_park::disc([x, y], radius_m, BRUSH_SIDES)]);
        let shape = open_park::shape_of(&self.land.open_parks);
        let before: f32 = self.land.open_parks.iter().map(OpenPark::area_m2).sum();
        let after = if on {
            let r = radius_m + 1.0;
            let around = [
                [x - r, y - r],
                [x + r, y - r],
                [x + r, y + r],
                [x - r, y + r],
            ];
            let blocked = self.not_open(&self.ground(), &around);
            open_park::union(&shape, &open_park::minus(&brush, &blocked))
        } else {
            open_park::minus(&shape, &brush)
        };
        let old = std::mem::take(&mut self.land.open_parks);
        self.land.open_parks = open_park::parks_of(&after);
        self.share_open_parks(&old);
        let now: f32 = self.land.open_parks.iter().map(OpenPark::area_m2).sum();
        (now - before).abs()
    }

    /// Takes the ground that streets and stations now hold out of the
    /// park on open ground (after the streets changed), and works out
    /// again where each piece counts as park.
    pub(crate) fn fit_open_parks(&mut self) {
        if self.land.open_parks.is_empty() {
            return;
        }
        let boxes: Vec<[f32; 4]> = self.land.open_parks.iter().map(OpenPark::bounds).collect();
        let near = |q: &Quad| {
            let (x0, x1) = q.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                (lo.min(p[0]), hi.max(p[0]))
            });
            let (y0, y1) = q.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                (lo.min(p[1]), hi.max(p[1]))
            });
            boxes
                .iter()
                .any(|b| x0 <= b[2] && x1 >= b[0] && y0 <= b[3] && y1 >= b[1])
        };
        let pos = self.network.positions();
        let cut: Vec<geo::Polygon<f64>> = street_sides(&self.network)
            .iter()
            .map(|s| band(pos[s.a as usize], pos[s.b as usize], s.setback_m))
            .chain(
                self.stations
                    .iter()
                    .filter_map(|st| self.station_footprint(st)),
            )
            .filter(|q| near(q))
            .map(|q| open_park::polygon(&q))
            .collect();
        let shape = open_park::shape_of(&self.land.open_parks);
        self.land.open_parks =
            open_park::parks_of(&open_park::minus(&shape, &open_park::union_all(cut)));
        self.share_open_parks(&[]);
    }

    /// Where each piece of park on open ground counts as park: the
    /// street corner nearest each part of it. Pieces unchanged since
    /// `old` keep their shares.
    fn share_open_parks(&mut self, old: &[OpenPark]) {
        let mut parks = std::mem::take(&mut self.land.open_parks);
        let pos = self.network.positions();
        for p in &mut parks {
            if let Some(o) = old
                .iter()
                .find(|o| o.outer == p.outer && o.holes == p.holes)
            {
                p.share = o.share.clone();
                continue;
            }
            // Only nodes that could be nearest to some point of the piece:
            // within d0 + 1.5 diag of its middle, where d0 is the middle's
            // own nearest node (exact: the same answer as every node).
            let [x0, y0, x1, y1] = p.bounds();
            let mid = [(x0 + x1) / 2.0, (y0 + y1) / 2.0];
            let Some(n0) = self.nearest_node(mid) else {
                continue;
            };
            let d = |n: usize, q: [f32; 2]| (pos[n][0] - q[0]).hypot(pos[n][1] - q[1]);
            let reach = d(n0 as usize, mid) + 1.5 * (x1 - x0).hypot(y1 - y0) + 1.0;
            let near: Vec<usize> = (0..pos.len())
                .filter(|&n| d(n, mid) <= reach && !self.network.out_edges(n as u32).is_empty())
                .collect();
            p.share_by(|q| {
                near.iter()
                    .copied()
                    .min_by(|&a, &b| d(a, q).total_cmp(&d(b, q)).then(a.cmp(&b)))
                    .map(|n| n as u32)
            });
        }
        self.land.open_parks = parks;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StreetKind;
    use lc_transit::Vehicle;

    /// A 200 m grid of local streets, two blocks by two.
    fn grid() -> City {
        let mut c = City::blank(3, 1_000);
        for v in [0.0, 200.0, 400.0] {
            c.draw_street([0.0, v], [400.0, v], StreetKind::Local);
            c.draw_street([v, 0.0], [v, 400.0], StreetKind::Local);
        }
        c
    }

    #[test]
    fn the_record_holds_every_street_lot_and_station() {
        let mut c = grid();
        let site = c.place_station_at([100.0, 8.0], Vehicle::Bus);
        assert!(site.is_some());
        let g = c.ground();
        let lots = c.land.parcels.iter().filter(|p| p.depth_m > 0.0).count();
        assert_eq!(
            g.len(),
            street_sides(&c.network).len() + lots + c.stations.len()
        );
        // Every lot stands clear of the streets and stations: lots are
        // cut round them.
        for (p, parcel) in c.land.parcels.iter().enumerate() {
            if parcel.depth_m <= 0.0 {
                continue;
            }
            let v = g.verdict(&parcel.corners(), Claim::Empty, &[Holder::Lot(p as u32)]);
            assert!(v.fits(), "lot {p} runs into {:?}", v.blocked_by);
        }
    }

    /// The brush fills every bit of open ground under it, right up to the
    /// lots, streets and stations round it (no seam), and none of theirs.
    #[test]
    fn painted_park_fills_open_ground_up_to_its_edges() {
        use geo::{Area, BooleanOps};
        let mut c = grid();
        assert!(c.place_station_at([100.0, 8.0], Vehicle::Bus).is_some());
        // Off a street, over its lots and a station, and a block's middle.
        for (x, y, r) in [
            (100.0, 20.0, 20.0),
            (300.0, 300.0, 30.0),
            (200.0, 100.0, 15.0),
        ] {
            c.paint_open_park(x, y, r, true);
        }
        let parks = open_park::shape_of(&c.land.open_parks);
        assert!(parks.unsigned_area() > 2_000.0);
        let g = c.ground();
        let everywhere = [
            [-10.0, -10.0],
            [410.0, -10.0],
            [410.0, 410.0],
            [-10.0, 410.0],
        ];
        let taken = c.not_open(&g, &everywhere);
        let on_taken = open_park::overlap_m2(&parks, &taken);
        assert!(
            on_taken < 0.5,
            "{on_taken:.2} m² of park on lots, streets or stations"
        );
        for (x, y, r) in [
            (100.0f32, 20.0f32, 20.0f32),
            (300.0, 300.0, 30.0),
            (200.0, 100.0, 15.0),
        ] {
            let brush = MultiPolygon::new(vec![open_park::disc([x, y], r, BRUSH_SIDES)]);
            let open = brush.difference(&taken).unsigned_area();
            let park = open_park::overlap_m2(&brush, &parks);
            assert!(
                (open - park).abs() < 0.01 * open + 0.5,
                "at ({x}, {y}): {open:.1} m² open, {park:.1} m² park"
            );
        }
        // Clearing takes it all back.
        for (x, y, r) in [
            (100.0, 20.0, 25.0),
            (300.0, 300.0, 35.0),
            (200.0, 100.0, 20.0),
        ] {
            c.paint_open_park(x, y, r, false);
        }
        assert!(c.land.open_parks.is_empty());
    }

    /// Shares found among the nodes near each piece are the ones every
    /// node gives (oracle: [`City::nearest_node`] over all of them).
    #[test]
    fn park_shares_match_the_nearest_node_over_every_node() {
        let mut c = grid();
        for (x, y, r) in [
            (100.0, 100.0, 40.0),
            (300.0, 120.0, 25.0),
            (210.0, 300.0, 60.0),
            (5.0, 395.0, 30.0),
        ] {
            c.paint_open_park(x, y, r, true);
        }
        assert!(c.land.open_parks.len() >= 2);
        for p in &c.land.open_parks {
            let mut oracle = p.clone();
            oracle.share_by(|q| c.nearest_node(q));
            assert_eq!(p.share, oracle.share);
        }
    }
}
