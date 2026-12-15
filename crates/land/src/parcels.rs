//! Parcels and the buildings on them.

use lc_network::NodeId;

pub type ParcelId = u32;
pub type BuildingId = u32;

/// What a piece of floor space is used for. A building can mix any of
/// these, floor by floor; nothing restricts which uses go where.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Use {
    Housing,
    /// Shops, cafes, restaurants.
    Retail,
    Office,
    /// Light industry, workshops, logistics.
    Workshop,
    /// Schools, libraries, clinics: built by the city, not developers.
    Civic,
}

pub const USES: [Use; 5] = [
    Use::Housing,
    Use::Retail,
    Use::Office,
    Use::Workshop,
    Use::Civic,
];

impl Use {
    pub fn index(self) -> usize {
        self as usize
    }

    /// Floor area per unit: per home, or per job for workplaces.
    pub fn m2_per_unit(self) -> f32 {
        match self {
            Use::Housing => 75.0,
            Use::Retail => 40.0,
            Use::Office => 20.0,
            Use::Workshop => 60.0,
            Use::Civic => 30.0,
        }
    }
}

/// A piece of land that can hold one building.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parcel {
    /// Network node its front door opens onto.
    pub node: NodeId,
    pub area_m2: f32,
}

/// A building: a footprint, a height and floor space per use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Building {
    pub parcel: ParcelId,
    pub footprint_m2: f32,
    pub floors: u8,
    /// Floor area per use, indexed by [`Use::index`].
    pub floor_m2: [f32; 5],
    /// Parking spaces provided on site.
    pub parking: u32,
    /// Simulated day it was completed.
    pub built_day: u32,
}

impl Building {
    pub fn total_floor_m2(&self) -> f32 {
        self.floor_m2.iter().sum()
    }

    /// Homes or jobs of one use.
    pub fn units(&self, u: Use) -> f32 {
        self.floor_m2[u.index()] / u.m2_per_unit()
    }

    /// Is more than one use present? (Mixed use is the norm, not the
    /// exception, in walkable places.)
    pub fn is_mixed_use(&self) -> bool {
        self.floor_m2.iter().filter(|&&a| a > 0.0).count() > 1
    }
}

/// All land in the city. At most one building per parcel.
#[derive(Clone, Debug, Default)]
pub struct Land {
    pub parcels: Vec<Parcel>,
    pub buildings: Vec<Building>,
    /// Building standing on each parcel, if any.
    pub occupant: Vec<Option<BuildingId>>,
}

impl Land {
    pub fn add_parcel(&mut self, node: NodeId, area_m2: f32) -> ParcelId {
        self.parcels.push(Parcel { node, area_m2 });
        self.occupant.push(None);
        (self.parcels.len() - 1) as ParcelId
    }

    /// One parcel per node of a grid of square blocks (a block of side
    /// `block_m` is shared by its four corners).
    pub fn one_parcel_per_node(node_count: usize, block_m: f32) -> Land {
        let mut land = Land::default();
        for n in 0..node_count as NodeId {
            land.add_parcel(n, block_m * block_m / 4.0);
        }
        land
    }

    /// Puts `b` on its parcel, replacing anything already there. Returns
    /// the new building's id.
    pub fn build(&mut self, b: Building) -> BuildingId {
        let p = b.parcel as usize;
        match self.occupant[p] {
            Some(old) => {
                self.buildings[old as usize] = b;
                old
            }
            None => {
                self.buildings.push(b);
                let id = (self.buildings.len() - 1) as BuildingId;
                self.occupant[p] = Some(id);
                id
            }
        }
    }

    /// Total floor area of one use at each network node.
    pub fn floor_by_node(&self, u: Use, node_count: usize) -> Vec<f32> {
        let mut out = vec![0.0; node_count];
        for b in &self.buildings {
            let node = self.parcels[b.parcel as usize].node as usize;
            out[node] += b.floor_m2[u.index()];
        }
        out
    }

    /// Homes or jobs of one use at each network node.
    pub fn units_by_node(&self, u: Use, node_count: usize) -> Vec<f32> {
        self.floor_by_node(u, node_count)
            .into_iter()
            .map(|a| a / u.m2_per_unit())
            .collect()
    }

    /// Share of buildings with more than one use.
    pub fn mixed_use_share(&self) -> f64 {
        if self.buildings.is_empty() {
            return 0.0;
        }
        self.buildings.iter().filter(|b| b.is_mixed_use()).count() as f64
            / self.buildings.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuild_replaces_and_units_count() {
        let mut land = Land::one_parcel_per_node(4, 100.0);
        assert_eq!(land.parcels[0].area_m2, 2_500.0);
        let mut floor = [0.0; 5];
        floor[Use::Housing.index()] = 750.0;
        let b = Building {
            parcel: 2,
            footprint_m2: 250.0,
            floors: 3,
            floor_m2: floor,
            parking: 0,
            built_day: 0,
        };
        let id = land.build(b);
        assert_eq!(land.units_by_node(Use::Housing, 4)[2], 10.0);
        assert!(!land.buildings[id as usize].is_mixed_use());
        floor[Use::Retail.index()] = 200.0;
        let id2 = land.build(Building {
            floor_m2: floor,
            ..b
        });
        assert_eq!(id, id2);
        assert_eq!(land.buildings.len(), 1);
        assert!(land.buildings[0].is_mixed_use());
        assert_eq!(land.mixed_use_share(), 1.0);
    }
}
