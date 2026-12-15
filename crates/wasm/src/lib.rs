//! WebAssembly bindings for the browser viewer.
//!
//! The viewer only reads state and pulls levers; every rule stays in the
//! Rust crates. Bulk data crosses the boundary as flat typed arrays (one
//! fixed-size record per item) so the viewer can feed them straight into
//! GPU buffers without per-item objects.

use lc_land::parcels::USES;
use lc_network::Modes;
use lc_sim::scenario::sandbox_town;
use lc_sim::{City, StreetKind};
use lc_transit::Vehicle;
use wasm_bindgen::prelude::*;

/// Floats per building record in [`Sim::buildings`].
pub const BUILDING_STRIDE: usize = 9;
/// Floats per car record in [`Sim::cars_at`].
pub const MOVER_STRIDE: usize = 4;
/// Values per street record in [`Sim::streets`].
pub const STREET_STRIDE: usize = 4;

/// Street kinds in [`Sim::streets`].
pub const STREET_CAR_FREE: u32 = 0;
pub const STREET_LOCAL: u32 = 1;
pub const STREET_AVENUE: u32 = 2;
pub const STREET_EXPRESSWAY: u32 = 3;
pub const STREET_REMOVED: u32 = 4;

/// A running city, owned by the viewer.
#[wasm_bindgen]
pub struct Sim {
    city: City,
    /// Start node of every edge, for placing cars on links.
    edge_from: Vec<u32>,
}

#[wasm_bindgen]
impl Sim {
    /// A new, empty sandbox town.
    #[wasm_bindgen(constructor)]
    pub fn new(seed: u32) -> Sim {
        let mut city = sandbox_town(seed as u64);
        city.record_drives = true;
        let g = &city.network;
        let mut edge_from = vec![0; g.edge_count()];
        for a in 0..g.node_count() as u32 {
            for i in g.edge_range(a) {
                edge_from[i] = a;
            }
        }
        Sim { city, edge_from }
    }

    /// Current simulated day.
    pub fn day(&self) -> u32 {
        self.city.day() as u32
    }

    pub fn households(&self) -> u32 {
        self.city.population.household_count() as u32
    }

    pub fn people(&self) -> u32 {
        self.city.population.person_count() as u32
    }

    /// Node coordinates in metres as `[x0, y0, x1, y1, ...]`.
    pub fn node_positions(&self) -> Vec<f32> {
        self.city
            .network
            .positions()
            .iter()
            .flat_map(|p| [p[0], p[1]])
            .collect()
    }

    /// One record per two-way street segment (each direction pair is
    /// reported once, from the lower node id): `[from, to, kind, edge]`,
    /// where `kind` is one of the `STREET_*` constants and `edge` is the
    /// index of the `from -> to` edge, for looking up per-edge traffic.
    pub fn streets(&self) -> Vec<u32> {
        let g = &self.city.network;
        let mut out = Vec::new();
        for a in 0..g.node_count() as u32 {
            for i in g.edge_range(a) {
                let e = g.edge(i);
                if a >= e.to {
                    continue;
                }
                let kind = if e.modes == Modes::empty() {
                    STREET_REMOVED
                } else if !e.modes.contains(Modes::CAR) {
                    STREET_CAR_FREE
                } else if !e.modes.contains(Modes::WALK) {
                    STREET_EXPRESSWAY
                } else if e.car_ms * 10 < e.length_m * 1000 {
                    // Faster than 10 m/s: an avenue.
                    STREET_AVENUE
                } else {
                    STREET_LOCAL
                };
                out.extend_from_slice(&[a, e.to, kind, i as u32]);
            }
        }
        out
    }

    /// One record per building, [`BUILDING_STRIDE`] floats each:
    /// `[x, y, footprint_m2, floors, housing_m2, retail_m2, office_m2,
    /// workshop_m2, civic_m2]`.
    pub fn buildings(&self) -> Vec<f32> {
        let pos = self.city.network.positions();
        let land = &self.city.land;
        let mut out = Vec::with_capacity(land.buildings.len() * BUILDING_STRIDE);
        for b in &land.buildings {
            let [x, y] = pos[land.parcels[b.parcel as usize].node as usize];
            out.extend_from_slice(&[x, y, b.footprint_m2, b.floors as f32]);
            for u in USES {
                out.push(b.floor_m2[u.index()]);
            }
        }
        out
    }

    /// Transit lines as JSON:
    /// `[{"name": "Tram 1", "vehicle": "tram", "nodes": [..]}, ...]`.
    pub fn lines_json(&self) -> String {
        let tt = &self.city.timetable;
        let items: Vec<String> = tt
            .routes
            .iter()
            .map(|r| {
                let vehicle = match r.vehicle {
                    Vehicle::Bus => "bus",
                    Vehicle::Tram => "tram",
                    Vehicle::Metro => "metro",
                    Vehicle::Rail => "rail",
                };
                let nodes: Vec<String> = r
                    .stops
                    .iter()
                    .map(|&s| tt.stops[s as usize].node.to_string())
                    .collect();
                format!(
                    "{{\"name\":{},\"vehicle\":\"{vehicle}\",\"nodes\":[{}]}}",
                    json_string(&r.name),
                    nodes.join(",")
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    /// Advances one day of growth: developers build, people move in.
    /// Returns the number of households that arrived.
    pub fn grow_day(&mut self) -> u32 {
        self.city.grow_day(0.1)
    }

    /// Plans everyone's trips and drives one day of traffic. Returns the
    /// day's summary as JSON.
    pub fn traffic_day(&mut self) -> String {
        let trips = self.city.trips.len();
        let s = self.city.run_traffic_day().clone();
        let trips = self.city.trips.len().max(trips);
        format!(
            "{{\"day\":{},\"trips\":{},\"car_trips\":{},\"mean_car_minutes\":{:.3},\"congestion_index\":{:.3}}}",
            s.day,
            trips,
            s.car_trips,
            s.mean_car_minutes,
            s.congestion_index()
        )
    }

    /// Daily car volume per edge from the last traffic day (empty before
    /// the first one). Index with the `edge` field of [`Sim::streets`].
    pub fn link_volume(&self) -> Vec<u32> {
        self.city
            .last_day
            .as_ref()
            .map(|d| d.link_volume.clone())
            .unwrap_or_default()
    }

    /// Cars on the road at `t_ms` (ms since midnight) during the last
    /// traffic day, [`MOVER_STRIDE`] floats each: `[x, y, dir_x, dir_y]`,
    /// where `dir` is the unit direction of travel. Empty before the first
    /// traffic day.
    pub fn cars_at(&self, t_ms: f64) -> Vec<f32> {
        let Some(drive) = &self.city.last_drive else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (link, frac) in drive.cars_at(t_ms.max(0.0) as u64) {
            let a = self.edge_from[link as usize];
            let b = self.city.network.edge(link as usize).to;
            self.push_mover(&mut out, a, b, frac);
        }
        out
    }

    /// Transit vehicles in service at `t_ms` by their timetable,
    /// [`MOVER_STRIDE`] + 1 floats each: `[x, y, dir_x, dir_y, kind]` with
    /// kind 0 bus, 1 tram, 2 metro, 3 rail.
    pub fn transit_at(&self, t_ms: f64) -> Vec<f32> {
        let tt = &self.city.timetable;
        let mut out = Vec::new();
        for v in tt.vehicles_at(t_ms.max(0.0) as u64) {
            let route = &tt.routes[v.route as usize];
            let i = v.stop_index as usize;
            let a = tt.stops[route.stops[i] as usize].node;
            let b = tt.stops[route.stops[(i + 1).min(route.stops.len() - 1)] as usize].node;
            self.push_mover(&mut out, a, b, v.fraction);
            out.push(match route.vehicle {
                Vehicle::Bus => 0.0,
                Vehicle::Tram => 1.0,
                Vehicle::Metro => 2.0,
                Vehicle::Rail => 3.0,
            });
        }
        out
    }

    /// Today's budget as JSON (money per day).
    pub fn budget_json(&self) -> String {
        let b = self.city.budget();
        format!(
            "{{\"income\":{:.2},\"spending\":{:.2},\"balance\":{:.2}}}",
            b.income(),
            b.spending(),
            b.balance()
        )
    }

    /// Rebuilds the street between nodes `a` and `b` (both directions) as
    /// `kind`, one of the `STREET_*` constants. Returns false if no street
    /// joins them or the kind is unknown. Call [`Sim::streets`] again after.
    pub fn set_street(&mut self, a: u32, b: u32, kind: u32) -> bool {
        let kind = match kind {
            STREET_CAR_FREE => StreetKind::CarFree,
            STREET_LOCAL => StreetKind::Local,
            STREET_AVENUE => StreetKind::Avenue,
            STREET_EXPRESSWAY => StreetKind::Expressway,
            STREET_REMOVED => StreetKind::Removed,
            _ => return false,
        };
        self.city.set_street(a, b, kind)
    }

    /// Current policy levers as JSON, keyed like [`Sim::set_policy`].
    pub fn policies_json(&self) -> String {
        let p = &self.city.policies;
        format!(
            "{{\"transit_fare\":{},\"parking_price\":{},\"fuel_tax_per_hour\":{},\"max_floors\":{},\"max_far\":{},\"max_lot_coverage\":{},\"parking_per_home\":{},\"parking_per_100m2_commercial\":{},\"building_tax_rate\":{},\"land_tax_rate\":{}}}",
            p.transit_fare,
            p.parking_price,
            p.fuel_tax_per_hour,
            p.max_floors,
            p.max_far,
            p.max_lot_coverage,
            p.parking_per_home,
            p.parking_per_100m2_commercial,
            p.building_tax_rate,
            p.land_tax_rate
        )
    }

    /// Sets a policy lever by name. Returns false for an unknown name.
    /// Names match the fields of `lc_economy::Policies`.
    pub fn set_policy(&mut self, name: &str, value: f64) -> bool {
        let p = &mut self.city.policies;
        match name {
            "transit_fare" => p.transit_fare = value,
            "parking_price" => p.parking_price = value,
            "fuel_tax_per_hour" => p.fuel_tax_per_hour = value,
            "max_floors" => p.max_floors = value.clamp(1.0, 60.0) as u8,
            "max_far" => p.max_far = value as f32,
            "max_lot_coverage" => p.max_lot_coverage = value as f32,
            "parking_per_home" => p.parking_per_home = value as f32,
            "parking_per_100m2_commercial" => p.parking_per_100m2_commercial = value as f32,
            "building_tax_rate" => p.building_tax_rate = value as f32,
            "land_tax_rate" => p.land_tax_rate = value as f32,
            _ => return false,
        }
        true
    }
}

impl Sim {
    fn push_mover(&self, out: &mut Vec<f32>, a: u32, b: u32, frac: f32) {
        let pos = self.city.network.positions();
        let ([ax, ay], [bx, by]) = (pos[a as usize], pos[b as usize]);
        let (dx, dy) = (bx - ax, by - ay);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        out.extend_from_slice(&[ax + dx * frac, ay + dy * frac, dx / len, dy / len]);
    }
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_starts_empty_with_streets_and_lines() {
        let sim = Sim::new(7);
        assert_eq!(sim.households(), 0);
        assert!(sim.buildings().is_empty());
        let pos = sim.node_positions();
        assert_eq!(pos.len(), 2 * 40 * 40);
        let streets = sim.streets();
        assert!(streets.len().is_multiple_of(STREET_STRIDE));
        // 40 x 40 grid: 2 * 40 * 39 two-way segments.
        assert_eq!(streets.len() / STREET_STRIDE, 2 * 40 * 39);
        let kinds: std::collections::BTreeSet<u32> =
            streets.chunks(STREET_STRIDE).map(|s| s[2]).collect();
        assert_eq!(kinds.len(), 4, "every street kind appears");
        let lines = sim.lines_json();
        assert!(lines.contains("\"Tram 1\"") && lines.contains("\"bus\""));
    }

    #[test]
    fn growing_builds_and_buildings_sit_on_nodes() {
        let mut sim = Sim::new(7);
        let mut arrived = 0;
        for _ in 0..10 {
            arrived += sim.grow_day();
        }
        assert!(arrived > 0 && sim.households() == arrived);
        let b = sim.buildings();
        assert!(!b.is_empty() && b.len().is_multiple_of(BUILDING_STRIDE));
        for r in b.chunks(BUILDING_STRIDE) {
            assert!(r[0] % 100.0 == 0.0 && r[1] % 100.0 == 0.0);
            assert!(r[3] >= 1.0);
            let floor: f32 = r[4..].iter().sum();
            assert!(floor > 0.0 && floor <= r[2] * r[3] * 1.001);
        }
    }

    #[test]
    fn traffic_day_fills_link_volumes() {
        let mut sim = Sim::new(7);
        for _ in 0..10 {
            sim.grow_day();
        }
        assert!(sim.link_volume().is_empty());
        let stats = sim.traffic_day();
        assert!(stats.contains("\"congestion_index\""));
        let vol = sim.link_volume();
        let streets = sim.streets();
        assert!(streets
            .chunks(STREET_STRIDE)
            .any(|s| vol[s[3] as usize] > 0));
    }

    #[test]
    fn replay_places_cars_and_trams_on_the_map() {
        let mut sim = Sim::new(7);
        for _ in 0..10 {
            sim.grow_day();
        }
        assert!(sim.cars_at(8.0 * 3.6e6).is_empty());
        sim.traffic_day();
        let max = 39.0 * 100.0;
        let on_map = |v: &[f32], stride: usize| {
            v.chunks(stride).all(|c| {
                (0.0..=max).contains(&c[0])
                    && (0.0..=max).contains(&c[1])
                    && ((c[2] * c[2] + c[3] * c[3]).sqrt() - 1.0).abs() < 1e-3
            })
        };
        // Morning peak has more cars than 3 am.
        let peak = sim.cars_at(8.0 * 3.6e6);
        let night = sim.cars_at(3.0 * 3.6e6);
        assert!(
            !peak.is_empty() && peak.len() > night.len(),
            "{} vs {}",
            peak.len(),
            night.len()
        );
        assert!(on_map(&peak, MOVER_STRIDE));
        let transit = sim.transit_at(8.0 * 3.6e6);
        assert!(!transit.is_empty() && on_map(&transit, MOVER_STRIDE + 1));
        assert!(sim.transit_at(2.0 * 3.6e6).is_empty(), "no service at 2 am");
    }

    #[test]
    fn policies_set_by_name() {
        let mut sim = Sim::new(1);
        assert!(sim.set_policy("transit_fare", 3.5));
        assert_eq!(sim.city.policies.transit_fare, 3.5);
        assert!(!sim.set_policy("zoning", 1.0));
    }

    #[test]
    fn street_tool_rebuilds_streets() {
        let mut sim = Sim::new(3);
        let find = |sim: &Sim, a: u32, b: u32| {
            sim.streets()
                .chunks(STREET_STRIDE)
                .find(|s| (s[0], s[1]) == (a.min(b), a.max(b)))
                .map(|s| s[2])
        };
        let (a, b) = (5 * 40 + 20, 6 * 40 + 20);
        assert_eq!(find(&sim, a, b), Some(STREET_AVENUE));
        assert!(sim.set_street(b, a, STREET_REMOVED));
        assert_eq!(find(&sim, a, b), Some(STREET_REMOVED));
        assert!(sim.set_street(a, b, STREET_CAR_FREE));
        assert_eq!(find(&sim, a, b), Some(STREET_CAR_FREE));
        assert!(!sim.set_street(a, b, 99));
        assert!(!sim.set_street(0, 1599, STREET_LOCAL));
    }

    #[test]
    fn policies_round_trip_through_json() {
        let mut sim = Sim::new(1);
        sim.set_policy("max_floors", 12.0);
        let json = sim.policies_json();
        assert!(json.contains("\"max_floors\":12") && json.contains("\"transit_fare\":2"));
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }
}
