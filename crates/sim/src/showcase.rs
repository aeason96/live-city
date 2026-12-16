//! Showcase cities: towns laid out to show what Live City can grow, each
//! inspired by a way real cities are planned (without copying any one),
//! on its own land. The viewer's start menu opens them already grown.
//!
//! A showcase is made in two steps, so what ships is readable and stable:
//!
//! 1. [`Showcase::lay_out`] lays the town out on day 0 with the demo
//!    generator ([`crate::demo`]) in the showcase's style, with its own
//!    policies. `live-city showcase-layouts docs/layouts/showcase` writes
//!    each as a layout file; those files are the source of truth, so a
//!    later change to the generator does not move a showcase's streets.
//! 2. `live-city showcase-saves docs/layouts/showcase <dir>` builds each
//!    layout, grows it [`Showcase::days`] days and runs one day of traffic,
//!    and writes `<id>.livecity` plus an `index.json` the viewer lists.
//!    The site's deploy does this, so the saves always match the code.

use crate::demo::{town_styled, Pattern, TownStyle};
use crate::{City, Landform, Terrain};

/// One showcase city.
#[derive(Clone, Debug)]
pub struct Showcase {
    /// File name, without extension.
    pub id: &'static str,
    pub name: &'static str,
    /// One line for the start menu.
    pub blurb: &'static str,
    pub landform: Landform,
    pub seed: u64,
    /// Days grown before it is saved.
    pub days: u32,
    /// Export jobs it grows around: more grows a bigger city.
    pub base_jobs: u32,
    pub style: TownStyle,
    /// Tallest buildings allowed, floors.
    pub max_floors: u8,
    /// Densest building allowed, floor area over lot area; `None` keeps
    /// the default.
    pub max_far: Option<f32>,
    /// Most of a lot a building may cover; `None` keeps the default.
    pub max_lot_coverage: Option<f32>,
    /// Parking charge per car trip, dollars.
    pub parking_price: f64,
    /// Transit fare, dollars.
    pub transit_fare: f64,
}

impl Showcase {
    /// The town on day 0, laid out on the viewer's map.
    pub fn lay_out(&self) -> City {
        let l = crate::layout::MAP_ORIGIN_M;
        let terrain = Terrain::generate(
            self.seed,
            self.landform,
            [l, l],
            crate::layout::MAP_SIZE_M,
            crate::layout::MAP_CELL_M,
        );
        let mut city = town_styled(self.seed, terrain, crate::layout::MAP_SIDE_M, &self.style);
        city.base_jobs = self.base_jobs;
        city.policies.max_floors = self.max_floors;
        if let Some(far) = self.max_far {
            city.policies.max_far = far;
        }
        if let Some(cover) = self.max_lot_coverage {
            city.policies.max_lot_coverage = cover;
        }
        city.policies.parking_price = self.parking_price;
        city.policies.transit_fare = self.transit_fare;
        city
    }
}

/// Every showcase city, in the order the start menu lists them.
pub fn all() -> Vec<Showcase> {
    let radial = TownStyle::default();
    vec![
        Showcase {
            id: "riverside",
            name: "Riverside",
            blurb: "An old market town on a river: ring boulevard, roundabouts, trams over the bridges.",
            landform: Landform::RiverValley,
            seed: 7,
            days: 120,
            base_jobs: 6_000,
            style: TownStyle { spokes: Some(6), reach_m: 1_250.0, ..radial.clone() },
            max_far: None,
            max_lot_coverage: None,
            max_floors: 8,
            parking_price: 1.0,
            transit_fare: 2.0,
        },
        Showcase {
            id: "harbour",
            name: "Harbour Point",
            blurb: "A port town fanning out from the sea front, with a promenade along the shore.",
            landform: Landform::Coast,
            seed: 18,
            days: 120,
            base_jobs: 6_000,
            style: TownStyle { shore: true, spokes: Some(7), reach_m: 1_250.0, ..radial.clone() },
            max_far: None,
            max_lot_coverage: None,
            max_floors: 10,
            parking_price: 1.0,
            transit_fare: 2.0,
        },
        Showcase {
            id: "grand-grid",
            name: "Grandview",
            blurb: "A planned city of square blocks, diagonal boulevards meeting at a central place, with two metro lines.",
            landform: Landform::Flat,
            seed: 21,
            days: 140,
            base_jobs: 9_000,
            style: TownStyle {
                pattern: Pattern::Grand,
                spokes: Some(4),
                reach_m: 1_300.0,
                metro: true,
                ..radial.clone()
            },
            max_far: None,
            max_lot_coverage: None,
            max_floors: 16,
            parking_price: 3.0,
            transit_fare: 1.5,
        },
        Showcase {
            id: "hill-town",
            name: "Highcombe",
            blurb: "A mountain town between a lake and a stream, its streets following the contours.",
            landform: Landform::Highlands,
            seed: 21,
            days: 120,
            base_jobs: 5_000,
            style: TownStyle { spokes: Some(5), reach_m: 1_300.0, ..radial.clone() },
            max_far: None,
            max_lot_coverage: None,
            max_floors: 6,
            parking_price: 1.0,
            transit_fare: 2.0,
        },
        Showcase {
            id: "lakeside",
            name: "Lakemere",
            blurb: "A transit city by the lakes: dense core, metro under the boulevards, pricey parking.",
            landform: Landform::Lakes,
            seed: 44,
            days: 140,
            base_jobs: 9_000,
            style: TownStyle { shore: true, spokes: Some(7), reach_m: 1_300.0, metro: true, ..radial.clone() },
            max_far: None,
            max_lot_coverage: None,
            max_floors: 14,
            parking_price: 4.0,
            transit_fare: 1.0,
        },
        Showcase {
            id: "lanes",
            name: "Laneside Heights",
            blurb: "Towers as tall and dense as the rules allow, with a maze of narrow shopping lanes between them.",
            landform: Landform::Flat,
            seed: 31,
            days: 150,
            base_jobs: 20_000,
            style: TownStyle {
                pattern: Pattern::Superblocks,
                reach_m: 900.0,
                metro: true,
                ..TownStyle::default()
            },
            max_floors: 30,
            max_far: Some(12.0),
            max_lot_coverage: Some(0.9),
            parking_price: 4.0,
            transit_fare: 1.0,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every showcase lays out as one town with transit, and its layout
    /// file in docs/layouts/showcase builds.
    #[test]
    fn showcases_lay_out_and_their_files_build() {
        for s in all() {
            let city = s.lay_out();
            let map = city.street_map.as_ref().unwrap();
            assert!(
                map.streets.len() > 800,
                "{}: {} streets",
                s.id,
                map.streets.len()
            );
            assert!(
                city.lines.len() >= 3,
                "{}: {} lines",
                s.id,
                city.lines.len()
            );
            let path = format!(
                "{}/../../docs/layouts/showcase/{}.json",
                env!("CARGO_MANIFEST_DIR"),
                s.id
            );
            let json = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
            let built = crate::layout::build_json(&json).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert!(
                built.street_map.as_ref().unwrap().streets.len() > 800,
                "{path}"
            );
        }
    }
}
