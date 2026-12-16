//! Building a city from a blank map: the player draws streets and transit
//! lines, and the rest of the simulation (land, growth, travel) follows.
//!
//! The street map is the source of truth. After every edit the routable
//! network is rebuilt from it and the timetable from the drawn lines. Nodes
//! are never removed, so homes, workplaces, parcels and stops keep their
//! node ids; per-edge state (learned driving times, the last day's traffic)
//! is reset because edge order changes.

use crate::station_site::Siting;
use crate::{City, StreetKind, StreetMap, Terrain};
use lc_network::curve::Shape;
use lc_network::{shortest_path_m, Graph, Modes, NodeId};
use lc_transit::{Timetable, Vehicle};

/// A transit line as the player drew it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LineSpec {
    pub name: String,
    pub vehicle: Vehicle,
    /// Stops in order, by node. Vehicles run both ways.
    pub stops: Vec<NodeId>,
    /// Minutes between departures from each end.
    pub headway_min: u32,
}

/// A transit station: where a line's vehicles are based and its first trip
/// starts. Buses have a bus station, trams a tram station, metro trains a
/// subway station (and every metro stop is one).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Station {
    pub node: NodeId,
    pub vehicle: Vehicle,
    /// How it stands beside its street, for a station the player placed
    /// on a street (see [`City::place_station_at`]); `None` for one placed
    /// at a node, which faces the way its line leaves.
    #[serde(default)]
    pub siting: Option<Siting>,
}

/// Dwell at every stop, ms.
const DWELL_MS: u64 = 20_000;
/// Service hours: first and last departure from each end.
const FIRST_MS: u64 = 5 * 3_600_000;
const LAST_MS: u64 = 23 * 3_600_000 + 30 * 60_000;
/// Most undo steps kept.
const UNDO_DEPTH: usize = 50;

/// Average running speed between stops, m/s, before dwell time: buses
/// share streets with traffic; trams have their own track along streets;
/// metro runs straight in tunnels.
pub fn running_speed_mps(vehicle: Vehicle) -> f32 {
    {
        match vehicle {
            Vehicle::Bus => 5.0,
            Vehicle::Tram => 6.0,
            Vehicle::Metro => 11.0,
            Vehicle::Rail => 15.0,
        }
    }
}

/// Streets a vehicle runs along between stops: buses wherever cars may
/// drive; trams on streets with room for track, the ones open to walking
/// (local streets, avenues and car-free streets, not expressways). `None`
/// for metro and rail, which run straight in their own tunnels and cuttings.
pub fn street_modes(vehicle: Vehicle) -> Option<Modes> {
    match vehicle {
        Vehicle::Bus => Some(Modes::CAR),
        Vehicle::Tram => Some(Modes::WALK),
        Vehicle::Metro | Vehicle::Rail => None,
    }
}

/// One stretch of a line between consecutive stops.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hop {
    /// Nodes the vehicle passes, from one stop to the next, both included.
    pub nodes: Vec<NodeId>,
    /// Length, metres.
    pub metres: f32,
}

impl City {
    /// The way a `vehicle` runs through `stops`, one [`Hop`] per pair of
    /// consecutive stops. Buses and trams take the shortest way along the
    /// streets they may use (see [`street_modes`]), so the player clicks
    /// only where the stops are, not every corner between them; metro and
    /// rail run straight. `None` if a stop is not a node or the next stop
    /// cannot be reached along those streets.
    pub fn line_hops(&self, vehicle: Vehicle, stops: &[NodeId]) -> Option<Vec<Hop>> {
        let n = self.network.node_count() as NodeId;
        if stops.iter().any(|&s| s >= n) {
            return None;
        }
        let positions = self.network.positions();
        let distance = |a: NodeId, b: NodeId| {
            let (p, q) = (positions[a as usize], positions[b as usize]);
            (p[0] - q[0]).hypot(p[1] - q[1])
        };
        stops
            .windows(2)
            .map(|w| match street_modes(vehicle) {
                Some(uses) => shortest_path_m(&self.network, w[0], w[1], uses).map(|(_, nodes)| {
                    // Measured along the nodes, so curves count at their
                    // true length rather than in whole metres per street.
                    let metres = nodes.windows(2).map(|s| distance(s[0], s[1])).sum();
                    Hop { nodes, metres }
                }),
                None => Some(Hop {
                    nodes: vec![w[0], w[1]],
                    metres: distance(w[0], w[1]),
                }),
            })
            .collect()
    }

    /// An empty map with an economic base of `base_jobs` export jobs, ready
    /// for the player to draw streets.
    pub fn blank(seed: u64, base_jobs: u32) -> City {
        let mut city = City::new(seed, Graph::from_edges(0, &[]).with_positions(Vec::new()));
        city.street_map = Some(StreetMap::new());
        city.base_jobs = base_jobs;
        city
    }

    /// An empty map on `terrain`, ready for the player to draw streets.
    pub fn blank_on(seed: u64, base_jobs: u32, terrain: Terrain) -> City {
        let mut city = City::blank(seed, base_jobs);
        city.set_terrain(Some(terrain));
        city
    }

    /// Draws a street of `kind` between two points (metres) and returns
    /// its nodes in order. See [`StreetMap::draw`] for snapping and
    /// junctions. Does nothing on a city without a street map.
    pub fn draw_street(&mut self, from: [f32; 2], to: [f32; 2], kind: StreetKind) -> Vec<NodeId> {
        let mut path = Vec::new();
        self.edit_map(|m| {
            path = m.draw(from, to, kind);
            !path.is_empty()
        });
        path
    }

    /// Draws a road of `kind` shaped as `shape`: straight, a bend, a
    /// freeform curve or a circle. A curve becomes a chain of short
    /// streets that follows it (see [`lc_network::curve`]), so its length,
    /// lots and routes are the curve's own. Returns the nodes along it in
    /// order (a circle starts and ends at the same node), or an empty
    /// list if nothing was drawn. One undo step.
    pub fn draw_shape(&mut self, shape: &Shape, kind: StreetKind) -> Vec<NodeId> {
        if let Shape::Straight { from, to } = *shape {
            return self.draw_street(from, to, kind);
        }
        let points = shape.vertices();
        if points.len() < 2 {
            return Vec::new();
        }
        let mut path = Vec::new();
        self.edit_map(|m| {
            path = m.draw_path(&points, shape.is_closed(), kind);
            !path.is_empty()
        });
        path
    }

    /// The station for `vehicle` at `node`, by index, if there is one.
    pub fn station_at(&self, node: NodeId, vehicle: Vehicle) -> Option<usize> {
        self.stations
            .iter()
            .position(|s| s.node == node && s.vehicle == vehicle)
    }

    /// Whether a station for `vehicle` can stand at `node`: on a street the
    /// vehicle may use (see [`street_modes`]); metro stations anywhere on
    /// the street network.
    fn station_fits(&self, node: NodeId, vehicle: Vehicle) -> bool {
        if node as usize >= self.network.node_count() {
            return false;
        }
        let uses = street_modes(vehicle).unwrap_or(Modes::from_bits(u8::MAX));
        self.network
            .out_edges(node)
            .iter()
            .any(|e| e.modes.intersects(uses))
    }

    /// Places a station for `vehicle` at `node`. Returns its index, or
    /// `None` if one is already there or it cannot stand there (see
    /// `station_fits`). One undo step.
    pub fn place_station(&mut self, node: NodeId, vehicle: Vehicle) -> Option<usize> {
        if self.station_at(node, vehicle).is_some() || !self.station_fits(node, vehicle) {
            return None;
        }
        self.snapshot();
        self.stations.push(Station {
            node,
            vehicle,
            siting: None,
        });
        Some(self.stations.len() - 1)
    }

    /// Removes station `index` and the lines that start or end there.
    /// Returns false if there is none. One undo step.
    pub fn remove_station(&mut self, index: usize) -> bool {
        let Some(&st) = self.stations.get(index) else {
            return false;
        };
        self.snapshot();
        self.stations.remove(index);
        self.lines.retain(|l| {
            l.vehicle != st.vehicle
                || (l.stops.first() != Some(&st.node) && l.stops.last() != Some(&st.node))
        });
        if st.siting.is_some() {
            // Its ground goes back to lots.
            self.rebuild_network();
        } else {
            self.rebuild_timetable();
        }
        true
    }

    /// Adds a transit line. It must start at a station for its vehicle
    /// (see [`City::place_station`]); every metro stop is a subway station,
    /// so one is built at each metro stop that has none. Buses and trams
    /// follow the streets from stop to stop (see [`City::line_hops`]).
    /// Returns false if it has fewer than two distinct stops, does not
    /// start at a station, a stop is not a node of the map, a stop cannot
    /// be reached along streets the vehicle may use, or the headway is zero.
    pub fn add_line(&mut self, line: LineSpec) -> bool {
        let mut distinct = line.stops.clone();
        distinct.dedup();
        if distinct.len() < 2
            || line.headway_min == 0
            || self.station_at(distinct[0], line.vehicle).is_none()
            || self.line_hops(line.vehicle, &distinct).is_none()
        {
            return false;
        }
        if line.vehicle == Vehicle::Metro
            && distinct
                .iter()
                .any(|&s| !self.station_fits(s, Vehicle::Metro))
        {
            return false;
        }
        self.snapshot();
        if line.vehicle == Vehicle::Metro {
            for &s in &distinct {
                if self.station_at(s, Vehicle::Metro).is_none() {
                    self.stations.push(Station {
                        node: s,
                        vehicle: Vehicle::Metro,
                        siting: None,
                    });
                }
            }
        }
        self.lines.push(LineSpec {
            stops: distinct,
            ..line
        });
        self.rebuild_timetable();
        true
    }

    /// Removes transit line `index`. Returns false if there is none.
    pub fn remove_line(&mut self, index: usize) -> bool {
        if index >= self.lines.len() {
            return false;
        }
        self.snapshot();
        self.lines.remove(index);
        self.rebuild_timetable();
        true
    }

    /// Undoes the last street or line edit. Returns false if there is
    /// nothing to undo. Nodes added since stay (unused), so nothing that
    /// refers to a node breaks.
    pub fn undo(&mut self) -> bool {
        let Some((mut map, lines, stations)) = self.history.pop() else {
            return false;
        };
        if let Some(current) = &self.street_map {
            // Keep every node created since, so node ids stay valid.
            map.nodes = current.nodes.clone();
            self.street_map = Some(map);
        }
        self.lines = lines;
        self.stations = stations;
        self.rebuild_network();
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Applies `edit` to the street map, keeping an undo step if it
    /// reports a change, then rebuilds the network.
    pub(crate) fn edit_map(&mut self, edit: impl FnOnce(&mut StreetMap) -> bool) -> bool {
        let Some(map) = self.street_map.as_mut() else {
            return false;
        };
        let before = map.clone();
        if !edit(map) {
            return false;
        }
        self.history
            .push((before, self.lines.clone(), self.stations.clone()));
        if self.history.len() > UNDO_DEPTH {
            self.history.remove(0);
        }
        self.rebuild_network();
        true
    }

    pub(crate) fn snapshot(&mut self) {
        let map = self.street_map.clone().unwrap_or_default();
        self.history
            .push((map, self.lines.clone(), self.stations.clone()));
        if self.history.len() > UNDO_DEPTH {
            self.history.remove(0);
        }
    }

    /// Rebuilds the network from the street map, lays out lots along the
    /// streets, and rebuilds the timetable.
    pub(crate) fn rebuild_network(&mut self) {
        if let Some(map) = &self.street_map {
            self.network = map.to_graph();
        }
        self.apply_heights();
        // The blocks changed: lots along the changed streets are laid out
        // anew, and buildings on lots that are gone are demolished.
        self.lay_out_lots();
        // Edge order changed: per-edge state no longer lines up.
        self.car_weights.clear();
        self.foot_volume.clear();
        self.last_day = None;
        self.last_drive = None;
        self.rebuild_timetable();
    }

    /// Builds the timetable from the drawn lines. Stops at the same node
    /// are shared, so lines meeting there allow transfers. Buses and trams
    /// run along the streets between stops (see [`City::line_hops`]), and
    /// their run times follow those streets' length; metro and rail run
    /// straight. A hop whose streets were since removed runs straight, a
    /// third longer than the crow flies.
    fn rebuild_timetable(&mut self) {
        let mut tt = Timetable::default();
        let mut stop_of: Vec<Option<u32>> = vec![None; self.network.node_count()];
        let positions = self.network.positions();
        for line in &self.lines {
            let stops: Vec<u32> = line
                .stops
                .iter()
                .map(|&node| {
                    *stop_of[node as usize]
                        .get_or_insert_with(|| tt.add_stop(&format!("Stop {node}"), node))
                })
                .collect();
            let hops: Vec<Hop> = line
                .stops
                .windows(2)
                .map(|w| {
                    self.line_hops(line.vehicle, w)
                        .and_then(|mut h| h.pop())
                        .unwrap_or_else(|| {
                            let (p, q) = (positions[w[0] as usize], positions[w[1] as usize]);
                            let straight = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt();
                            Hop {
                                nodes: vec![w[0], w[1]],
                                metres: straight * 1.3,
                            }
                        })
                })
                .collect();
            let speed = running_speed_mps(line.vehicle);
            let runs: Vec<u64> = hops
                .iter()
                .map(|h| ((h.metres / speed) * 1000.0).round().max(30_000.0) as u64)
                .collect();
            let (fwd, bwd) = tt.add_frequency_line(
                &line.name,
                line.vehicle,
                &stops,
                &runs,
                DWELL_MS,
                line.headway_min as u64 * 60_000,
                FIRST_MS,
                LAST_MS,
            );
            // Streets run both ways, so the way back retraces the way out.
            let back: Vec<Vec<NodeId>> = hops
                .iter()
                .rev()
                .map(|h| h.nodes.iter().rev().copied().collect())
                .collect();
            tt.set_path(fwd, hops.into_iter().map(|h| h.nodes).collect());
            tt.set_path(bwd, back);
        }
        self.timetable = tt;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Places the line's first station, then adds the line.
    fn add(city: &mut City, line: LineSpec) -> bool {
        if let Some(&first) = line.stops.first() {
            city.place_station(first, line.vehicle);
        }
        city.add_line(line)
    }

    fn line(stops: Vec<NodeId>) -> LineSpec {
        LineSpec {
            name: "Tram A".into(),
            vehicle: Vehicle::Tram,
            stops,
            headway_min: 6,
        }
    }

    #[test]
    fn drawing_builds_the_network_and_land() {
        let mut city = City::blank(1, 1_000);
        assert_eq!(city.network.node_count(), 0);
        let path = city.draw_street([0.0, 0.0], [500.0, 0.0], StreetKind::Avenue);
        assert_eq!(path.len(), 6);
        assert_eq!(city.network.node_count(), 6);
        assert_eq!(city.network.edge_count(), 10);
        // Both sides of the avenue are lined with lots about 14 m wide (36
        // along its 500 m, running on past the nodes between its
        // stretches), starting behind its 10.5 m setback.
        // Three more lots face each dead end.
        let lots = &city.land.parcels;
        let (sides, ends): (Vec<&lc_land::parcels::Parcel>, Vec<_>) = lots.iter().partition(|p| {
            (0.0..=500.0).contains(&p.front[0][0])
                && (0.0..=500.0).contains(&p.front[1][0])
                && p.front[0][1] == p.front[1][1]
        });
        assert_eq!(sides.len(), 2 * 36);
        assert_eq!(ends.len(), 2 * 3);
        assert!(ends.iter().all(|p| p.node == path[0] || p.node == path[5]));
        for p in sides {
            let y = p.front[0][1];
            assert!((y.abs() - 10.5).abs() < 1e-3 && p.depth_m == 28.0);
            assert!(path.contains(&p.node));
        }
        assert_eq!(city.network.positions()[path[5] as usize], [500.0, 0.0]);
    }

    #[test]
    fn lines_follow_the_streets_and_share_stops() {
        let mut city = City::blank(1, 1_000);
        let ew = city.draw_street([0.0, 500.0], [1000.0, 500.0], StreetKind::Local);
        let ns = city.draw_street([500.0, 0.0], [500.0, 1000.0], StreetKind::Local);
        let centre = ew[5];
        assert!(ns.contains(&centre), "the roads meet in the middle");
        assert!(add(&mut city, line(vec![ew[0], centre, ew[10]])));
        assert!(add(
            &mut city,
            LineSpec {
                name: "Bus 1".into(),
                vehicle: Vehicle::Bus,
                ..line(vec![ns[0], centre, ns[10]])
            }
        ));
        let tt = &city.timetable;
        assert_eq!(tt.stops.len(), 5, "the centre stop is shared");
        assert_eq!(tt.routes.len(), 4, "two lines, both directions");
        // Tram: 500 m at 6 m/s = 83 s per hop, plus dwell.
        let trip = &tt.routes[0].trips[0];
        assert!((trip[1].0 - trip[0].1).abs_diff(83_333) <= 2);
        assert!(!add(&mut city, line(vec![ew[0]])), "one stop is not a line");
        assert!(
            !add(&mut city, line(vec![ew[0], 9_999])),
            "stops must exist"
        );
        assert!(city.remove_line(0));
        assert_eq!(city.timetable.routes.len(), 2);
    }

    /// A 3 x 3 grid of 100 m blocks; `kind(i, vertical)` builds street `i`.
    fn grid(kind: impl Fn(usize, bool) -> StreetKind) -> City {
        let mut city = City::blank(1, 1_000);
        for i in 0..4 {
            let c = i as f32 * 100.0;
            city.draw_street([0.0, c], [300.0, c], kind(i, false));
            city.draw_street([c, 0.0], [c, 300.0], kind(i, true));
        }
        city
    }

    fn node_at(city: &City, p: [f32; 2]) -> NodeId {
        city.street_map
            .as_ref()
            .unwrap()
            .nearest_node(p, 1.0)
            .unwrap()
    }

    #[test]
    fn buses_follow_streets_round_the_block_not_across_it() {
        let mut city = grid(|_, _| StreetKind::Local);
        // Opposite corners of the middle block: 141 m as the crow flies,
        // 200 m round the block.
        let (a, b) = (
            node_at(&city, [100.0, 100.0]),
            node_at(&city, [200.0, 200.0]),
        );
        assert!(add(
            &mut city,
            LineSpec {
                name: "Bus 1".into(),
                vehicle: Vehicle::Bus,
                ..line(vec![a, b])
            }
        ));
        let tt = &city.timetable;
        let pos = city.network.positions();
        for route in &tt.routes {
            assert_eq!(route.path.len(), 1);
            let hop = &route.path[0];
            assert_eq!(hop.len(), 3, "one corner between the stops");
            // Every step of the way is a street.
            for w in hop.windows(2) {
                assert!(city.network.out_edges(w[0]).iter().any(|e| e.to == w[1]));
                let (p, q) = (pos[w[0] as usize], pos[w[1] as usize]);
                assert!(
                    (p[0] - q[0]).abs() < 0.01 || (p[1] - q[1]).abs() < 0.01,
                    "diagonal {p:?} {q:?}"
                );
            }
        }
        // Run time is the street distance at bus speed: 200 m / 5 m/s.
        let trip = &tt.routes[0].trips[0];
        assert!((trip[1].0 - trip[0].1).abs_diff(40_000) <= 2);
        // Two stops only: the corner between them is no stop.
        assert_eq!(tt.stops.len(), 2);
    }

    #[test]
    fn each_vehicle_keeps_to_streets_it_may_use() {
        // The middle east-west street is car-free; the middle north-south
        // one is an expressway.
        let city = grid(|i, vertical| match (i, vertical) {
            (1, false) => StreetKind::CarFree,
            (1, true) => StreetKind::Expressway,
            _ => StreetKind::Local,
        });
        let (a, b) = (node_at(&city, [0.0, 100.0]), node_at(&city, [300.0, 100.0]));
        let hop = |city: &City, v: Vehicle| city.line_hops(v, &[a, b]).unwrap()[0].metres;
        // The tram runs straight down the car-free street; the bus goes
        // round it.
        assert!((hop(&city, Vehicle::Tram) - 300.0).abs() < 0.1);
        assert!((hop(&city, Vehicle::Bus) - 500.0).abs() < 0.1);
        let (c, d) = (node_at(&city, [100.0, 0.0]), node_at(&city, [100.0, 300.0]));
        let hop = |v: Vehicle| city.line_hops(v, &[c, d]).unwrap()[0].metres;
        // The bus may take the expressway; the tram goes round it.
        assert!((hop(Vehicle::Bus) - 300.0).abs() < 0.1);
        assert!((hop(Vehicle::Tram) - 500.0).abs() < 0.1);
        // Metro runs straight under everything.
        let corner = node_at(&city, [200.0, 200.0]);
        let metro = city.line_hops(Vehicle::Metro, &[a, corner]).unwrap();
        assert_eq!(metro[0].nodes, vec![a, corner]);
        // A stop no bus can reach is refused.
        let mut island = City::blank(1, 1_000);
        let x = island.draw_street([0.0, 0.0], [100.0, 0.0], StreetKind::Local);
        let y = island.draw_street([0.0, 500.0], [100.0, 500.0], StreetKind::Local);
        let bus = LineSpec {
            name: "Bus 1".into(),
            vehicle: Vehicle::Bus,
            ..line(vec![x[0], y[0]])
        };
        assert!(!add(&mut island, bus.clone()));
        assert!(add(
            &mut island,
            LineSpec {
                vehicle: Vehicle::Metro,
                ..bus
            }
        ));
    }

    #[test]
    fn lines_start_at_stations() {
        let mut city = grid(|i, vertical| match (i, vertical) {
            (1, false) => StreetKind::CarFree,
            (1, true) => StreetKind::Expressway,
            _ => StreetKind::Local,
        });
        let corner = node_at(&city, [0.0, 0.0]);
        let far = node_at(&city, [300.0, 300.0]);
        let bus = |stops: Vec<NodeId>| LineSpec {
            name: "Bus 1".into(),
            vehicle: Vehicle::Bus,
            ..line(stops)
        };
        // No station yet: no line.
        assert!(!city.add_line(bus(vec![corner, far])));
        // A tram station does not serve buses.
        assert!(city.place_station(corner, Vehicle::Tram).is_some());
        assert!(!city.add_line(bus(vec![corner, far])));
        assert_eq!(city.place_station(corner, Vehicle::Bus), Some(1));
        assert_eq!(
            city.place_station(corner, Vehicle::Bus),
            None,
            "one per kind per spot"
        );
        assert!(city.add_line(bus(vec![corner, far])));
        // Stations stand on streets their vehicles use: no bus station on
        // a car-free street, no tram station on an expressway.
        let mut apart = City::blank(1, 1_000);
        let walk = apart.draw_street([0.0, 0.0], [100.0, 0.0], StreetKind::CarFree)[0];
        let fast = apart.draw_street([0.0, 500.0], [300.0, 500.0], StreetKind::Expressway)[0];
        assert_eq!(apart.place_station(walk, Vehicle::Bus), None);
        assert_eq!(apart.place_station(fast, Vehicle::Tram), None);
        assert!(apart.place_station(walk, Vehicle::Tram).is_some());
        assert!(apart.place_station(fast, Vehicle::Bus).is_some());
        // Metro: every stop becomes a subway station.
        let m = node_at(&city, [200.0, 200.0]);
        assert!(city.place_station(m, Vehicle::Metro).is_some());
        let metro = LineSpec {
            name: "Metro 1".into(),
            vehicle: Vehicle::Metro,
            ..line(vec![m, corner, far])
        };
        assert!(city.add_line(metro));
        let subway: Vec<NodeId> = city
            .stations
            .iter()
            .filter(|s| s.vehicle == Vehicle::Metro)
            .map(|s| s.node)
            .collect();
        assert_eq!(subway, vec![m, corner, far]);
        // Removing the bus station takes its line with it.
        let lines = city.lines.len();
        assert!(city.remove_station(1));
        assert_eq!(city.lines.len(), lines - 1);
        assert!(city.lines.iter().all(|l| l.vehicle == Vehicle::Metro));
    }

    #[test]
    fn undo_restores_streets_and_lines_but_keeps_nodes() {
        let mut city = City::blank(1, 1_000);
        city.draw_street([0.0, 0.0], [200.0, 0.0], StreetKind::Local);
        let before = city.street_map.clone().unwrap();
        city.draw_street([100.0, -100.0], [100.0, 100.0], StreetKind::Local);
        assert!(city.network.node_count() > before.nodes.len());
        let nodes = city.network.node_count();
        assert!(city.undo());
        assert_eq!(city.street_map.as_ref().unwrap().streets, before.streets);
        assert_eq!(city.network.node_count(), nodes, "nodes stay");
        assert!(add(&mut city, line(vec![0, 2])));
        assert!(city.undo());
        assert!(city.lines.is_empty() && city.timetable.routes.is_empty());
        assert_eq!(city.stations.len(), 1, "the station stays one more step");
        assert!(city.undo());
        assert!(city.stations.is_empty());
        assert!(city.undo());
        assert!(!city.can_undo());
        assert!(city.street_map.as_ref().unwrap().streets.is_empty());
    }

    #[test]
    fn blank_city_grows_along_drawn_streets() {
        let mut city = City::blank(5, 1_500);
        for y in 0..=10 {
            let y = y as f32 * 100.0;
            city.draw_street([0.0, y], [1000.0, y], StreetKind::Local);
        }
        for x in 0..=10 {
            let x = x as f32 * 100.0;
            city.draw_street([x, 0.0], [x, 1000.0], StreetKind::Local);
        }
        assert_eq!(city.network.node_count(), 121);
        let mut people = 0;
        for _ in 0..20 {
            people += city.grow_day(0.2);
        }
        assert!(people > 100, "only {people} households arrived");
        assert!(!city.land.buildings.is_empty());
        let stats = city.run_traffic_day().clone();
        assert!(stats.car_trips > 0);
    }

    #[test]
    fn curved_streets_get_lots_on_both_sides() {
        let mut city = City::blank(1, 1_000);
        let ring = city.draw_shape(
            &Shape::Circle {
                centre: [0.0, 0.0],
                radius: 200.0,
            },
            StreetKind::Local,
        );
        assert_eq!(ring.first(), ring.last());
        let on_ring = |n: NodeId| ring.contains(&n);
        let lots = &city.land.parcels;
        let r = |p: [f32; 2]| p[0].hypot(p[1]);
        let outside = lots.iter().filter(|p| r(p.front[0]) > 200.0).count();
        let inside = lots.len() - outside;
        // 1,257 m of ring: about 85 lots a side if straight; the inside
        // loses a few to the tighter curve.
        assert!(outside >= 70, "{outside} lots outside");
        assert!(inside >= 55, "{inside} lots inside");
        for p in lots {
            assert!(on_ring(p.street[0]) && on_ring(p.street[1]));
            // Lots start behind the sidewalk, never on the carriageway.
            let gap = (r(p.front[0]) - 200.0).abs();
            assert!(
                gap > 6.0 && gap < 8.0,
                "lot front {gap} m from the centre line"
            );
        }
        // Undo takes the whole circle away in one step.
        assert!(city.undo());
        assert!(city.street_map.as_ref().unwrap().streets.is_empty());
    }

    #[test]
    fn cars_and_walkers_use_curves_at_their_true_length() {
        let mut city = City::blank(3, 1_000);
        // Two towns 600 m apart joined only by a half-circle avenue.
        let bend = city.draw_shape(
            &Shape::Bend {
                from: [0.0, 0.0],
                control: [300.0, 400.0],
                to: [600.0, 0.0],
            },
            StreetKind::Avenue,
        );
        let (a, b) = (bend[0], *bend.last().unwrap());
        let length: f32 = {
            let m = city.street_map.as_ref().unwrap();
            m.streets.iter().map(|s| m.length(s)).sum()
        };
        // The curve's own length, measured finely: the streets lose under
        // 0.3% of it to their chords.
        let at = |t: f32| {
            let u = 1.0 - t;
            [600.0 * t * t + 2.0 * u * t * 300.0, 2.0 * u * t * 400.0]
        };
        let arc: f32 = (0..10_000)
            .map(|k| {
                let (p, q) = (at(k as f32 / 1e4), at((k + 1) as f32 / 1e4));
                (q[0] - p[0]).hypot(q[1] - p[1])
            })
            .sum();
        assert!(length < arc && length > 0.997 * arc, "{length} vs {arc}");
        assert!(length > 1.2 * 600.0, "the bend is longer than the span");
        let walk_ms =
            lc_network::dijkstra(&city.network, a, lc_network::Profile::Walk)[b as usize].unwrap();
        let walk = walk_ms as f32 / 1000.0 * lc_network::WALK_SPEED_MPS;
        assert!((walk - length).abs() < 1.0, "{walk} vs {length}");
        let car_ms =
            lc_network::dijkstra(&city.network, a, lc_network::Profile::Car)[b as usize].unwrap();
        let expected = length / StreetKind::Avenue.speed_mps() * 1000.0;
        assert!((car_ms as f32 - expected).abs() < 0.01 * expected);
    }

    #[test]
    fn edits_are_ignored_without_a_map() {
        let mut city = crate::scenario::sandbox_town(1);
        assert!(city
            .draw_street([0.0, 0.0], [100.0, 0.0], StreetKind::Local)
            .is_empty());
        assert!(!city.undo());
    }
}
