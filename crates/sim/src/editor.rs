//! Building a city from a blank map: the player draws streets and transit
//! lines, and the rest of the simulation (land, growth, travel) follows.
//!
//! The street map is the source of truth. After every edit the routable
//! network is rebuilt from it and the timetable from the drawn lines. Nodes
//! are never removed, so homes, workplaces, parcels and stops keep their
//! node ids; per-edge state (learned driving times, the last day's traffic)
//! is reset because edge order changes.

use crate::{City, StreetKind, StreetMap, Terrain};
use lc_network::curve::Shape;
use lc_network::{dijkstra, Graph, NodeId, Profile};
use lc_transit::{Timetable, Vehicle};

/// A transit line as the player drew it.
#[derive(Clone, Debug, PartialEq)]
pub struct LineSpec {
    pub name: String,
    pub vehicle: Vehicle,
    /// Stops in order, by node. Vehicles run both ways.
    pub stops: Vec<NodeId>,
    /// Minutes between departures from each end.
    pub headway_min: u32,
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

impl City {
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

    /// Adds a transit line. Returns false if it has fewer than two distinct
    /// stops, a stop is not a node of the map, or the headway is zero.
    pub fn add_line(&mut self, line: LineSpec) -> bool {
        let n = self.network.node_count() as NodeId;
        let mut distinct = line.stops.clone();
        distinct.dedup();
        if distinct.len() < 2 || line.headway_min == 0 || line.stops.iter().any(|&s| s >= n) {
            return false;
        }
        self.snapshot();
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
        let Some((mut map, lines)) = self.history.pop() else {
            return false;
        };
        if let Some(current) = &self.street_map {
            // Keep every node created since, so node ids stay valid.
            map.nodes = current.nodes.clone();
            self.street_map = Some(map);
        }
        self.lines = lines;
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
        self.history.push((before, self.lines.clone()));
        if self.history.len() > UNDO_DEPTH {
            self.history.remove(0);
        }
        self.rebuild_network();
        true
    }

    fn snapshot(&mut self) {
        let map = self.street_map.clone().unwrap_or_default();
        self.history.push((map, self.lines.clone()));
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
        self.last_day = None;
        self.last_drive = None;
        self.rebuild_timetable();
    }

    /// Builds the timetable from the drawn lines. Stops at the same node
    /// are shared, so lines meeting there allow transfers. Run times follow
    /// the street network for buses and trams, straight lines for metro and
    /// rail.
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
            let speed = running_speed_mps(line.vehicle);
            let runs: Vec<u64> = line
                .stops
                .windows(2)
                .map(|w| {
                    let straight = {
                        let (p, q) = (positions[w[0] as usize], positions[w[1] as usize]);
                        ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
                    };
                    let metres = match line.vehicle {
                        Vehicle::Bus | Vehicle::Tram => {
                            street_distance_m(&self.network, w[0], w[1]).unwrap_or(straight * 1.3)
                        }
                        Vehicle::Metro | Vehicle::Rail => straight,
                    };
                    ((metres / speed) * 1000.0).round().max(30_000.0) as u64
                })
                .collect();
            tt.add_frequency_line(
                &line.name,
                line.vehicle,
                &stops,
                &runs,
                DWELL_MS,
                line.headway_min as u64 * 60_000,
                FIRST_MS,
                LAST_MS,
            );
        }
        self.timetable = tt;
    }
}

/// Shortest walking distance along streets between two nodes, metres.
fn street_distance_m(g: &Graph, a: NodeId, b: NodeId) -> Option<f32> {
    dijkstra(g, a, Profile::Walk)[b as usize]
        .map(|ms| ms as f32 / 1000.0 * lc_network::WALK_SPEED_MPS)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // Both sides of the avenue are lined with lots about 14 m wide (7 to
        // each 100 m stretch), starting behind its 10.5 m setback.
        let lots = &city.land.parcels;
        assert_eq!(lots.len(), 2 * 5 * 7);
        for p in lots {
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
        assert!(city.add_line(line(vec![ew[0], centre, ew[10]])));
        assert!(city.add_line(LineSpec {
            name: "Bus 1".into(),
            vehicle: Vehicle::Bus,
            ..line(vec![ns[0], centre, ns[10]])
        }));
        let tt = &city.timetable;
        assert_eq!(tt.stops.len(), 5, "the centre stop is shared");
        assert_eq!(tt.routes.len(), 4, "two lines, both directions");
        // Tram: 500 m at 6 m/s = 83 s per hop, plus dwell.
        let trip = &tt.routes[0].trips[0];
        assert!((trip[1].0 - trip[0].1).abs_diff(83_333) <= 2);
        assert!(!city.add_line(line(vec![ew[0]])), "one stop is not a line");
        assert!(!city.add_line(line(vec![ew[0], 9_999])), "stops must exist");
        assert!(city.remove_line(0));
        assert_eq!(city.timetable.routes.len(), 2);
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
        assert!(city.add_line(line(vec![0, 2])));
        assert!(city.undo());
        assert!(city.lines.is_empty() && city.timetable.routes.is_empty());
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
        let walk = street_distance_m(&city.network, a, b).unwrap();
        assert!((walk - length).abs() < 1.0, "{walk} vs {length}");
        let car_ms = lc_network::dijkstra(&city.network, a, Profile::Car)[b as usize].unwrap();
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
