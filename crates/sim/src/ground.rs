//! The city's record of what stands on the ground (see
//! [`lc_land::ground`]): streets, stations, lots and park on open ground,
//! built from the city's own lists whenever a tool needs to know what a
//! new claim would run into.

use crate::{street_sides, City};
use lc_land::ground::{band, square, Claim, Ground, Holder};
use lc_land::{Public, PARK_CELL_M};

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
        for (i, c) in self.land.park_cells.iter().enumerate() {
            let at = [c.x as f32 * PARK_CELL_M, c.y as f32 * PARK_CELL_M];
            g.add(
                square(at, PARK_CELL_M),
                Holder::ParkCell(i as u32),
                Claim::Park,
            );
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

    /// Whether park may go on the open ground of cell `c`: out of the
    /// water, off every lot (by the cell's middle: a lawn may reach a
    /// little under a lot's edge) and wholly clear of every street (as
    /// far back as lots start) and station.
    pub(crate) fn cell_is_open(&self, ground: &Ground, c: (i32, i32)) -> bool {
        let mid = lc_land::parcels::cell_centre(c);
        if self.terrain.as_ref().is_some_and(|t| t.is_water(mid)) {
            return false;
        }
        if ground
            .at(mid)
            .iter()
            .any(|(h, _)| matches!(h, Holder::Lot(_)))
        {
            return false;
        }
        let at = [c.0 as f32 * PARK_CELL_M, c.1 as f32 * PARK_CELL_M];
        ground
            .verdict(&square(at, PARK_CELL_M), Claim::Park, &[])
            .blocked_by
            .iter()
            .all(|(h, _)| matches!(h, Holder::Lot(_) | Holder::ParkCell(_)))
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
}
