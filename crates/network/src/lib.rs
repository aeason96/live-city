//! The city's multimodal network as one sparse directed graph.
//!
//! Edges are stored in compressed sparse row (CSR) form: all edges leaving
//! node `n` live in `edges[offsets[n]..offsets[n + 1]]`. This keeps memory
//! flat and cache friendly, which matters for routing millions of trips.
//!
//! [`dijkstra`] is the *reference* shortest-path implementation. It is slow
//! but obviously correct, and every faster router (contraction hierarchies,
//! RAPTOR) must be tested against it.

pub mod ch;
pub mod curve;
pub mod graded;
pub mod rng;
pub mod streetmap;
pub mod synthetic;
pub mod terrain;

pub use ch::{ChQuery, ContractionHierarchy, Route};

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Index of a node in a [`Graph`].
pub type NodeId = u32;

/// Set of travel modes allowed on an edge, as bit flags.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Modes(u8);

impl Modes {
    pub const WALK: Modes = Modes(1 << 0);
    pub const BIKE: Modes = Modes(1 << 1);
    pub const CAR: Modes = Modes(1 << 2);
    pub const BUS: Modes = Modes(1 << 3);
    pub const TRAM: Modes = Modes(1 << 4);
    pub const RAIL: Modes = Modes(1 << 5);

    pub const fn empty() -> Modes {
        Modes(0)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn from_bits(bits: u8) -> Modes {
        Modes(bits)
    }

    pub const fn union(self, other: Modes) -> Modes {
        Modes(self.0 | other.0)
    }

    pub const fn contains(self, other: Modes) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn intersects(self, other: Modes) -> bool {
        self.0 & other.0 != 0
    }
}

impl std::ops::BitOr for Modes {
    type Output = Modes;
    fn bitor(self, rhs: Modes) -> Modes {
        self.union(rhs)
    }
}

/// Walking speed used for every walkable edge, metres per second.
pub const WALK_SPEED_MPS: f32 = 1.4;
/// Typical urban cycling speed, metres per second (about 16 km/h).
pub const BIKE_SPEED_MPS: f32 = 4.5;

/// A way of moving over the street network. Each profile has its own
/// speeds, so one network serves walkers, cyclists and drivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Profile {
    Walk,
    Bike,
    Car,
}

impl Profile {
    pub const ALL: [Profile; 3] = [Profile::Walk, Profile::Bike, Profile::Car];

    /// The edge permission this profile needs.
    pub fn mode(self) -> Modes {
        match self {
            Profile::Walk => Modes::WALK,
            Profile::Bike => Modes::BIKE,
            Profile::Car => Modes::CAR,
        }
    }
}

/// Input description of one directed edge, used to build a [`Graph`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSpec {
    pub from: NodeId,
    pub to: NodeId,
    /// Length in metres.
    pub length_m: f32,
    /// Free-flow speed in metres per second.
    pub speed_mps: f32,
    pub modes: Modes,
}

/// A stored edge. Travel times are precomputed in integer milliseconds per
/// profile so routing is fully deterministic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Edge {
    pub to: NodeId,
    pub length_m: u32,
    pub walk_ms: u32,
    pub bike_ms: u32,
    /// Free-flow driving time. Congestion is applied on top by `movement`.
    pub car_ms: u32,
    pub modes: Modes,
}

impl Edge {
    /// Travel time for `profile`, or `None` if the profile may not use it.
    pub fn travel_ms(&self, profile: Profile) -> Option<u32> {
        if !self.modes.contains(profile.mode()) {
            return None;
        }
        Some(match profile {
            Profile::Walk => self.walk_ms,
            Profile::Bike => self.bike_ms,
            Profile::Car => self.car_ms,
        })
    }
}

fn ms(length_m: f32, speed_mps: f32) -> u32 {
    ((length_m / speed_mps) * 1000.0).round() as u32
}

/// How much longer walking takes on a `grade` (rise over run, negative
/// downhill) than on the flat: Tobler's hiking function, fastest on a
/// gentle 5% descent. 10% uphill takes about 1.4 times as long.
pub fn walk_grade_factor(grade: f32) -> f32 {
    (3.5 * ((grade + 0.05).abs() - 0.05)).exp()
}

/// How much longer cycling takes on a `grade` than on the flat: each 1% of
/// climb adds 15%, about what an everyday rider putting out 150 W loses
/// (a 10% hill cuts 16 km/h to 6.5 km/h); downhill is faster, by at most
/// a third, as riders brake for safety.
pub fn bike_grade_factor(grade: f32) -> f32 {
    if grade >= 0.0 {
        1.0 + 15.0 * grade
    } else {
        (1.0 / (1.0 - 3.0 * grade)).max(0.75)
    }
}

/// Directed graph in CSR form.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Graph {
    offsets: Vec<u32>,
    edges: Vec<Edge>,
    /// Optional node coordinates in metres (x east, y north), for drawing
    /// and spatial queries. Routing never reads them.
    positions: Vec<[f32; 2]>,
}

impl Graph {
    /// Builds a graph with `node_count` nodes from a list of edges.
    ///
    /// # Panics
    /// Panics if an edge refers to a node `>= node_count`, or has a
    /// non-positive speed or negative length.
    pub fn from_edges(node_count: usize, specs: &[EdgeSpec]) -> Graph {
        let mut counts = vec![0u32; node_count + 1];
        for e in specs {
            assert!((e.from as usize) < node_count && (e.to as usize) < node_count);
            assert!(e.speed_mps > 0.0 && e.length_m >= 0.0);
            counts[e.from as usize + 1] += 1;
        }
        for i in 1..counts.len() {
            counts[i] += counts[i - 1];
        }
        let offsets = counts.clone();
        let mut cursor = counts;
        let mut edges = vec![
            Edge {
                to: 0,
                length_m: 0,
                walk_ms: 0,
                bike_ms: 0,
                car_ms: 0,
                modes: Modes::empty()
            };
            specs.len()
        ];
        for e in specs {
            let slot = &mut cursor[e.from as usize];
            edges[*slot as usize] = Edge {
                to: e.to,
                length_m: e.length_m.round() as u32,
                walk_ms: ms(e.length_m, WALK_SPEED_MPS.min(e.speed_mps)),
                bike_ms: ms(e.length_m, BIKE_SPEED_MPS.min(e.speed_mps)),
                car_ms: ms(e.length_m, e.speed_mps),
                modes: e.modes,
            };
            *slot += 1;
        }
        Graph {
            offsets,
            edges,
            positions: Vec::new(),
        }
    }

    /// Attaches node coordinates in metres, one per node.
    ///
    /// # Panics
    /// Panics if `positions.len()` differs from the node count.
    pub fn with_positions(mut self, positions: Vec<[f32; 2]>) -> Graph {
        assert_eq!(positions.len(), self.node_count());
        self.positions = positions;
        self
    }

    /// Adjusts walking and cycling times for the slope of each edge, given
    /// the height of every node (metres). Uphill is slower on foot and much
    /// slower by bike; downhill a bike rolls faster. Driving times stay:
    /// city streets are not steep enough to slow a car. See
    /// [`walk_grade_factor`] and [`bike_grade_factor`].
    ///
    /// # Panics
    /// Panics if `heights.len()` differs from the node count.
    pub fn with_grades(mut self, heights: &[f32]) -> Graph {
        assert_eq!(heights.len(), self.node_count());
        for u in 0..self.node_count() {
            for i in self.offsets[u] as usize..self.offsets[u + 1] as usize {
                let e = &mut self.edges[i];
                if e.length_m == 0 {
                    continue;
                }
                let grade = (heights[e.to as usize] - heights[u]) / e.length_m as f32;
                e.walk_ms = (e.walk_ms as f32 * walk_grade_factor(grade)).round() as u32;
                e.bike_ms = (e.bike_ms as f32 * bike_grade_factor(grade)).round() as u32;
            }
        }
        self
    }

    /// Node coordinates in metres, or an empty slice if the graph has none.
    pub fn positions(&self) -> &[[f32; 2]] {
        &self.positions
    }

    pub fn node_count(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Global indices of the edges leaving `node`. Edge index `i` is stable
    /// for the life of the graph and is used as a link id by `movement`.
    pub fn edge_range(&self, node: NodeId) -> std::ops::Range<usize> {
        let n = node as usize;
        self.offsets[n] as usize..self.offsets[n + 1] as usize
    }

    /// Edge by global index.
    pub fn edge(&self, index: usize) -> &Edge {
        &self.edges[index]
    }

    /// All edges, indexed by global edge index.
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// Index of the cheapest edge `from -> to` usable by `profile`, judged by
    /// `weights` (per global edge index) when given, else free-flow times.
    pub fn find_edge(
        &self,
        from: NodeId,
        to: NodeId,
        profile: Profile,
        weights: Option<&[u32]>,
    ) -> Option<usize> {
        self.edge_range(from)
            .filter(|&i| self.edges[i].to == to)
            .filter_map(|i| {
                let free = self.edges[i].travel_ms(profile)?;
                Some((weights.map_or(free, |w| w[i]), i))
            })
            .min()
            .map(|(_, i)| i)
    }

    /// Edges leaving `node`.
    pub fn out_edges(&self, node: NodeId) -> &[Edge] {
        let n = node as usize;
        &self.edges[self.offsets[n] as usize..self.offsets[n + 1] as usize]
    }
}

/// Reference single-source shortest travel times (milliseconds) for one
/// profile. Unreachable nodes are `None`.
pub fn dijkstra(graph: &Graph, source: NodeId, profile: Profile) -> Vec<Option<u64>> {
    let mut dist: Vec<Option<u64>> = vec![None; graph.node_count()];
    let mut heap = BinaryHeap::new();
    dist[source as usize] = Some(0);
    heap.push(Reverse((0u64, source)));
    while let Some(Reverse((d, u))) = heap.pop() {
        if dist[u as usize].is_some_and(|best| d > best) {
            continue;
        }
        for e in graph.out_edges(u) {
            let Some(w) = e.travel_ms(profile) else {
                continue;
            };
            let nd = d + w as u64;
            let slot = &mut dist[e.to as usize];
            if slot.is_none_or(|old| nd < old) {
                *slot = Some(nd);
                heap.push(Reverse((nd, e.to)));
            }
        }
    }
    dist
}

/// Shortest path by length from `from` to `to` over edges open to any of
/// `uses`: the metres and the nodes along it, both ends included. `None`
/// if `to` cannot be reached. Ties go to the path found first, so the
/// result is deterministic.
pub fn shortest_path_m(
    graph: &Graph,
    from: NodeId,
    to: NodeId,
    uses: Modes,
) -> Option<(u64, Vec<NodeId>)> {
    let n = graph.node_count();
    let mut dist: Vec<Option<u64>> = vec![None; n];
    let mut prev: Vec<NodeId> = vec![NodeId::MAX; n];
    let mut heap = BinaryHeap::new();
    dist[from as usize] = Some(0);
    heap.push(Reverse((0u64, from)));
    while let Some(Reverse((d, u))) = heap.pop() {
        if dist[u as usize].is_some_and(|best| d > best) {
            continue;
        }
        if u == to {
            break;
        }
        for e in graph.out_edges(u) {
            if !e.modes.intersects(uses) {
                continue;
            }
            let nd = d + e.length_m as u64;
            let slot = &mut dist[e.to as usize];
            if slot.is_none_or(|old| nd < old) {
                *slot = Some(nd);
                prev[e.to as usize] = u;
                heap.push(Reverse((nd, e.to)));
            }
        }
    }
    let metres = dist[to as usize]?;
    let mut path = vec![to];
    let mut at = to;
    while at != from {
        at = prev[at as usize];
        path.push(at);
    }
    path.reverse();
    Some((metres, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: NodeId, to: NodeId, length_m: f32, speed_mps: f32, modes: Modes) -> EdgeSpec {
        EdgeSpec {
            from,
            to,
            length_m,
            speed_mps,
            modes,
        }
    }

    #[test]
    fn hills_slow_walkers_and_cyclists_but_not_cars() {
        let all = Modes::WALK | Modes::BIKE | Modes::CAR;
        let specs = [edge(0, 1, 100.0, 13.9, all), edge(1, 0, 100.0, 13.9, all)];
        let flat = Graph::from_edges(2, &specs);
        // 10 m up over 100 m: a 10% climb from node 0 to node 1.
        let hill = Graph::from_edges(2, &specs).with_grades(&[0.0, 10.0]);
        let (f_up, h_up) = (flat.edge(0), hill.edge(0));
        let h_down = hill.edge(1);
        assert_eq!(h_up.car_ms, f_up.car_ms);
        assert!(h_up.walk_ms as f32 > 1.35 * f_up.walk_ms as f32);
        assert_eq!(h_up.bike_ms * 2, f_up.bike_ms * 5);
        assert!(
            h_down.bike_ms < f_up.bike_ms && h_down.bike_ms as f32 >= 0.74 * f_up.bike_ms as f32
        );
        // Walking is fastest on a gentle descent.
        assert!(
            walk_grade_factor(-0.05) < 1.0 && walk_grade_factor(-0.05) < walk_grade_factor(-0.15)
        );
        assert_eq!(walk_grade_factor(0.0), 1.0);
        assert_eq!(
            Graph::from_edges(2, &specs)
                .with_grades(&[5.0, 5.0])
                .edges(),
            flat.edges()
        );
    }

    #[test]
    fn csr_groups_edges_by_source() {
        let g = Graph::from_edges(
            3,
            &[
                edge(2, 0, 10.0, 1.0, Modes::WALK),
                edge(0, 1, 10.0, 1.0, Modes::WALK),
                edge(0, 2, 10.0, 1.0, Modes::WALK),
            ],
        );
        assert_eq!(g.node_count(), 3);
        assert_eq!(g.edge_count(), 3);
        assert_eq!(g.out_edges(0).len(), 2);
        assert_eq!(g.out_edges(1).len(), 0);
        assert_eq!(g.out_edges(2)[0].to, 0);
    }

    #[test]
    fn walker_cannot_use_highway() {
        // 0 -> 1 by a fast car-only highway, or a slow footpath.
        let g = Graph::from_edges(
            2,
            &[
                edge(0, 1, 1000.0, 30.0, Modes::CAR),
                edge(0, 1, 800.0, 1.4, Modes::WALK),
            ],
        );
        let walk = dijkstra(&g, 0, Profile::Walk);
        let car = dijkstra(&g, 0, Profile::Car);
        assert_eq!(walk[1], Some(571_429));
        assert_eq!(car[1], Some(33_333));
    }

    #[test]
    fn walkers_and_cyclists_keep_their_own_pace() {
        // A 50 km/h avenue: drivers go 13.9 m/s, walkers 1.4, cyclists 4.5.
        let g = Graph::from_edges(
            2,
            &[edge(
                0,
                1,
                1000.0,
                13.9,
                Modes::WALK | Modes::BIKE | Modes::CAR,
            )],
        );
        assert_eq!(dijkstra(&g, 0, Profile::Walk)[1], Some(714_286));
        assert_eq!(dijkstra(&g, 0, Profile::Bike)[1], Some(222_222));
        assert_eq!(dijkstra(&g, 0, Profile::Car)[1], Some(71_942));
    }

    #[test]
    fn unreachable_is_none() {
        let g = Graph::from_edges(3, &[edge(0, 1, 5.0, 1.0, Modes::WALK)]);
        assert_eq!(dijkstra(&g, 0, Profile::Walk)[2], None);
    }

    #[test]
    fn shortest_path_m_matches_floyd_warshall() {
        for seed in 0..20 {
            let n = 25;
            let g = synthetic::random_graph(n, 80, seed);
            let uses = [Modes::WALK, Modes::CAR, Modes::WALK | Modes::BIKE][seed as usize % 3];
            // Oracle: all-pairs shortest lengths by Floyd-Warshall.
            let n = n as usize;
            let mut d = vec![vec![u64::MAX; n]; n];
            for (a, row) in d.iter_mut().enumerate() {
                row[a] = 0;
                for e in g.out_edges(a as NodeId) {
                    if e.modes.intersects(uses) {
                        row[e.to as usize] = row[e.to as usize].min(e.length_m as u64);
                    }
                }
            }
            for k in 0..n {
                for i in 0..n {
                    for j in 0..n {
                        if d[i][k] != u64::MAX && d[k][j] != u64::MAX {
                            d[i][j] = d[i][j].min(d[i][k] + d[k][j]);
                        }
                    }
                }
            }
            for (a, row) in d.iter().enumerate() {
                for (b, &want) in row.iter().enumerate() {
                    let got = shortest_path_m(&g, a as NodeId, b as NodeId, uses);
                    if want == u64::MAX {
                        assert!(got.is_none());
                        continue;
                    }
                    let (metres, path) = got.expect("reachable");
                    assert_eq!(metres, want);
                    assert_eq!((path[0], *path.last().unwrap()), (a as NodeId, b as NodeId));
                    // The path is made of usable edges adding up to its length.
                    let mut sum = 0;
                    for w in path.windows(2) {
                        sum += g
                            .out_edges(w[0])
                            .iter()
                            .filter(|e| e.to == w[1] && e.modes.intersects(uses))
                            .map(|e| e.length_m as u64)
                            .min()
                            .expect("edge on path");
                    }
                    assert_eq!(sum, metres);
                }
            }
        }
    }
}
