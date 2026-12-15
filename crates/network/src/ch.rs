//! Contraction hierarchies (CH) for fast point-to-point routing.
//!
//! Preprocessing contracts nodes one at a time in order of importance,
//! adding "shortcut" edges that preserve shortest-path distances among the
//! remaining nodes. A query then runs two small Dijkstra searches that only
//! ever move *up* the hierarchy and meet in the middle. On road networks this
//! is thousands of times faster than plain Dijkstra.
//!
//! One hierarchy is built per profile (walk, bike, car). Correctness is
//! checked against [`crate::dijkstra`] in tests.
//!
//! Congestion changes edge weights. For now the hierarchy is rebuilt once per
//! simulated day; a customizable CH (weights updated without re-ordering) is a
//! planned optimisation.

use crate::{Graph, NodeId, Profile};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const NO_VIA: NodeId = NodeId::MAX;
const INF: u64 = u64::MAX;

/// Maximum nodes a witness search may settle before giving up. Giving up
/// only adds an unnecessary shortcut; it never affects correctness.
const WITNESS_SETTLE_LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct UpEdge {
    /// Higher-ranked endpoint.
    other: NodeId,
    weight: u32,
    /// Contracted node this shortcut bypasses, or `NO_VIA` for an original edge.
    via: NodeId,
}

/// A contraction hierarchy for one travel mode.
#[derive(Clone, Debug)]
pub struct ContractionHierarchy {
    profile: Profile,
    rank: Vec<u32>,
    /// Upward edges `v -> other` for the forward search (CSR).
    fwd_offsets: Vec<u32>,
    fwd: Vec<UpEdge>,
    /// Upward edges for the backward search: original `other -> v` (CSR).
    bwd_offsets: Vec<u32>,
    bwd: Vec<UpEdge>,
}

/// Mutable graph used only during preprocessing.
struct Work {
    out: Vec<Vec<(NodeId, u32, NodeId)>>,
    inn: Vec<Vec<(NodeId, u32, NodeId)>>,
    contracted: Vec<bool>,
    contracted_neighbours: Vec<u32>,
    // Witness search scratch space.
    dist: Vec<u64>,
    touched: Vec<NodeId>,
}

impl Work {
    fn new(graph: &Graph, profile: Profile, weights: Option<&[u32]>) -> Work {
        let n = graph.node_count();
        let mut w = Work {
            out: vec![Vec::new(); n],
            inn: vec![Vec::new(); n],
            contracted: vec![false; n],
            contracted_neighbours: vec![0; n],
            dist: vec![INF; n],
            touched: Vec::new(),
        };
        for u in 0..n as NodeId {
            for i in graph.edge_range(u) {
                let e = graph.edge(i);
                if let Some(free) = e.travel_ms(profile) {
                    if e.to != u {
                        let t = weights.map_or(free, |ws| ws[i]);
                        w.add_edge(u, e.to, t, NO_VIA);
                    }
                }
            }
        }
        w
    }

    /// Adds `u -> v`, keeping only the cheapest parallel edge.
    fn add_edge(&mut self, u: NodeId, v: NodeId, weight: u32, via: NodeId) {
        if let Some(e) = self.out[u as usize].iter_mut().find(|e| e.0 == v) {
            if weight < e.1 {
                *e = (v, weight, via);
                let back = self.inn[v as usize]
                    .iter_mut()
                    .find(|e| e.0 == u)
                    .expect("in/out lists out of sync");
                *back = (u, weight, via);
            }
            return;
        }
        self.out[u as usize].push((v, weight, via));
        self.inn[v as usize].push((u, weight, via));
    }

    /// Shortest distance from `source` to `target` avoiding `skip` and
    /// contracted nodes, giving up above `limit`. Returns `INF` if not found.
    fn witness(&mut self, source: NodeId, target: NodeId, skip: NodeId, limit: u64) -> u64 {
        for &t in &self.touched {
            self.dist[t as usize] = INF;
        }
        self.touched.clear();
        let mut heap = BinaryHeap::new();
        self.dist[source as usize] = 0;
        self.touched.push(source);
        heap.push(Reverse((0u64, source)));
        let mut settled = 0;
        while let Some(Reverse((d, u))) = heap.pop() {
            if d > self.dist[u as usize] {
                continue;
            }
            if u == target || d > limit {
                break;
            }
            settled += 1;
            if settled > WITNESS_SETTLE_LIMIT {
                break;
            }
            for i in 0..self.out[u as usize].len() {
                let (v, w, _) = self.out[u as usize][i];
                if v == skip || self.contracted[v as usize] {
                    continue;
                }
                let nd = d + w as u64;
                if nd < self.dist[v as usize] {
                    if self.dist[v as usize] == INF {
                        self.touched.push(v);
                    }
                    self.dist[v as usize] = nd;
                    heap.push(Reverse((nd, v)));
                }
            }
        }
        self.dist[target as usize]
    }

    /// Shortcuts needed to contract `v`: `(u, w, weight)`.
    fn shortcuts(&mut self, v: NodeId) -> Vec<(NodeId, NodeId, u32)> {
        let ins: Vec<_> = self.inn[v as usize]
            .iter()
            .filter(|e| !self.contracted[e.0 as usize])
            .copied()
            .collect();
        let outs: Vec<_> = self.out[v as usize]
            .iter()
            .filter(|e| !self.contracted[e.0 as usize])
            .copied()
            .collect();
        let mut result = Vec::new();
        for &(u, wu, _) in &ins {
            for &(w, ww, _) in &outs {
                if u == w {
                    continue;
                }
                let via_v = wu as u64 + ww as u64;
                if self.witness(u, w, v, via_v) > via_v {
                    result.push((u, w, via_v.min(u32::MAX as u64) as u32));
                }
            }
        }
        result
    }

    fn degree(&self, v: NodeId) -> i64 {
        let live = |l: &Vec<(NodeId, u32, NodeId)>| {
            l.iter().filter(|e| !self.contracted[e.0 as usize]).count() as i64
        };
        live(&self.out[v as usize]) + live(&self.inn[v as usize])
    }

    fn priority(&mut self, v: NodeId) -> i64 {
        let added = self.shortcuts(v).len() as i64;
        let edge_difference = added - self.degree(v);
        4 * edge_difference + 2 * self.contracted_neighbours[v as usize] as i64
    }
}

impl ContractionHierarchy {
    /// Preprocesses `graph` for one travel profile at free-flow speeds.
    pub fn build(graph: &Graph, profile: Profile) -> ContractionHierarchy {
        Self::build_inner(graph, profile, None)
    }

    /// Preprocesses with custom per-edge weights (ms, indexed by global edge
    /// index), e.g. congested driving times. Edges the profile may not use
    /// stay excluded whatever their weight.
    pub fn build_with_weights(
        graph: &Graph,
        profile: Profile,
        weights: &[u32],
    ) -> ContractionHierarchy {
        assert_eq!(weights.len(), graph.edge_count());
        Self::build_inner(graph, profile, Some(weights))
    }

    fn build_inner(
        graph: &Graph,
        profile: Profile,
        weights: Option<&[u32]>,
    ) -> ContractionHierarchy {
        let n = graph.node_count();
        let mut work = Work::new(graph, profile, weights);

        let mut queue = BinaryHeap::new();
        for v in 0..n as NodeId {
            queue.push(Reverse((work.priority(v), v)));
        }

        let mut rank = vec![0u32; n];
        let mut fwd_lists: Vec<Vec<UpEdge>> = vec![Vec::new(); n];
        let mut bwd_lists: Vec<Vec<UpEdge>> = vec![Vec::new(); n];
        let mut next_rank = 0u32;

        while let Some(Reverse((prio, v))) = queue.pop() {
            if work.contracted[v as usize] {
                continue;
            }
            // Lazy update: re-evaluate; if it got worse, try again later.
            let fresh = work.priority(v);
            if fresh > prio {
                if let Some(Reverse((next, _))) = queue.peek() {
                    if fresh > *next {
                        queue.push(Reverse((fresh, v)));
                        continue;
                    }
                }
            }

            for (u, w, weight) in work.shortcuts(v) {
                work.add_edge(u, w, weight, v);
            }
            for &(w, weight, via) in &work.out[v as usize] {
                if !work.contracted[w as usize] {
                    fwd_lists[v as usize].push(UpEdge {
                        other: w,
                        weight,
                        via,
                    });
                }
            }
            for &(u, weight, via) in &work.inn[v as usize] {
                if !work.contracted[u as usize] {
                    bwd_lists[v as usize].push(UpEdge {
                        other: u,
                        weight,
                        via,
                    });
                }
            }
            work.contracted[v as usize] = true;
            rank[v as usize] = next_rank;
            next_rank += 1;
            let neighbours: Vec<NodeId> = work.out[v as usize]
                .iter()
                .chain(work.inn[v as usize].iter())
                .map(|e| e.0)
                .collect();
            for u in neighbours {
                work.contracted_neighbours[u as usize] += 1;
            }
            // Free memory of the contracted node's lists for neighbours
            // incrementally is unnecessary: they are skipped via `contracted`.
        }

        let (fwd_offsets, fwd) = to_csr(fwd_lists);
        let (bwd_offsets, bwd) = to_csr(bwd_lists);
        ContractionHierarchy {
            profile,
            rank,
            fwd_offsets,
            fwd,
            bwd_offsets,
            bwd,
        }
    }

    pub fn profile(&self) -> Profile {
        self.profile
    }

    pub fn node_count(&self) -> usize {
        self.rank.len()
    }

    /// Number of edges in the hierarchy, shortcuts included.
    pub fn edge_count(&self) -> usize {
        self.fwd.len() + self.bwd.len()
    }

    fn fwd_edges(&self, v: NodeId) -> &[UpEdge] {
        &self.fwd[self.fwd_offsets[v as usize] as usize..self.fwd_offsets[v as usize + 1] as usize]
    }

    fn bwd_edges(&self, v: NodeId) -> &[UpEdge] {
        &self.bwd[self.bwd_offsets[v as usize] as usize..self.bwd_offsets[v as usize + 1] as usize]
    }

    /// Appends the original-graph nodes of edge `from -> to` (excluding
    /// `from`) to `path`, recursively unpacking shortcuts.
    fn unpack(&self, from: NodeId, to: NodeId, weight: u32, via: NodeId, path: &mut Vec<NodeId>) {
        if via == NO_VIA {
            path.push(to);
            return;
        }
        // Both halves are upward edges out of `via`: via <- from (bwd) and
        // via -> to (fwd). Take the cheapest pair matching `weight`.
        let first = self
            .bwd_edges(via)
            .iter()
            .filter(|e| e.other == from)
            .min_by_key(|e| e.weight)
            .copied()
            .expect("shortcut first half missing");
        let second = self
            .fwd_edges(via)
            .iter()
            .filter(|e| e.other == to)
            .min_by_key(|e| e.weight)
            .copied()
            .expect("shortcut second half missing");
        debug_assert_eq!(first.weight as u64 + second.weight as u64, weight as u64);
        self.unpack(from, via, first.weight, first.via, path);
        self.unpack(via, to, second.weight, second.via, path);
    }
}

fn to_csr(lists: Vec<Vec<UpEdge>>) -> (Vec<u32>, Vec<UpEdge>) {
    let mut offsets = Vec::with_capacity(lists.len() + 1);
    let mut edges = Vec::new();
    offsets.push(0);
    for l in lists {
        edges.extend(l);
        offsets.push(edges.len() as u32);
    }
    (offsets, edges)
}

/// A route found by [`ChQuery::route`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub travel_ms: u64,
    /// Original-graph nodes from source to target inclusive.
    pub nodes: Vec<NodeId>,
}

/// Reusable query state. Create one per thread and reuse it: a query only
/// touches the nodes it visits, so it costs nothing proportional to the city.
pub struct ChQuery<'a> {
    ch: &'a ContractionHierarchy,
    dist: [Vec<u64>; 2],
    parent: [Vec<(NodeId, u32, NodeId)>; 2],
    touched: Vec<NodeId>,
    heaps: [BinaryHeap<Reverse<(u64, NodeId)>>; 2],
}

impl<'a> ChQuery<'a> {
    pub fn new(ch: &'a ContractionHierarchy) -> ChQuery<'a> {
        let n = ch.node_count();
        ChQuery {
            ch,
            dist: [vec![INF; n], vec![INF; n]],
            parent: [vec![(NO_VIA, 0, NO_VIA); n], vec![(NO_VIA, 0, NO_VIA); n]],
            touched: Vec::new(),
            heaps: [BinaryHeap::new(), BinaryHeap::new()],
        }
    }

    fn reset(&mut self) {
        for &t in &self.touched {
            for dist in &mut self.dist {
                dist[t as usize] = INF;
            }
        }
        self.touched.clear();
        self.heaps[0].clear();
        self.heaps[1].clear();
    }

    /// Returns `(meeting node, distance)` or `None` if unreachable.
    fn search(&mut self, source: NodeId, target: NodeId) -> Option<(NodeId, u64)> {
        self.reset();
        self.dist[0][source as usize] = 0;
        self.dist[1][target as usize] = 0;
        self.touched.push(source);
        self.touched.push(target);
        self.heaps[0].push(Reverse((0, source)));
        self.heaps[1].push(Reverse((0, target)));
        let mut best = INF;
        let mut meet = NO_VIA;
        if source == target {
            return Some((source, 0));
        }
        loop {
            let tops = [
                self.heaps[0].peek().map_or(INF, |r| r.0 .0),
                self.heaps[1].peek().map_or(INF, |r| r.0 .0),
            ];
            let side = if tops[0] <= tops[1] { 0 } else { 1 };
            if tops[side] >= best {
                break;
            }
            let Reverse((d, u)) = self.heaps[side].pop().expect("non-empty");
            if d > self.dist[side][u as usize] {
                continue;
            }
            let other = self.dist[1 - side][u as usize];
            if other != INF && d + other < best {
                best = d + other;
                meet = u;
            }
            let edges = if side == 0 {
                self.ch.fwd_edges(u)
            } else {
                self.ch.bwd_edges(u)
            };
            for e in edges {
                let nd = d + e.weight as u64;
                let slot = &mut self.dist[side][e.other as usize];
                if nd < *slot {
                    if self.dist[0][e.other as usize] == INF
                        && self.dist[1][e.other as usize] == INF
                    {
                        self.touched.push(e.other);
                    }
                    self.dist[side][e.other as usize] = nd;
                    self.parent[side][e.other as usize] = (u, e.weight, e.via);
                    self.heaps[side].push(Reverse((nd, e.other)));
                }
            }
        }
        (best != INF).then_some((meet, best))
    }

    /// Shortest travel time in milliseconds, or `None` if unreachable.
    pub fn distance(&mut self, source: NodeId, target: NodeId) -> Option<u64> {
        self.search(source, target).map(|(_, d)| d)
    }

    /// Shortest route with its full node sequence in the original graph.
    pub fn route(&mut self, source: NodeId, target: NodeId) -> Option<Route> {
        let (meet, travel_ms) = self.search(source, target)?;
        // Forward half: walk parents from meet back to source.
        let mut up = Vec::new();
        let mut v = meet;
        while v != source {
            let (p, w, via) = self.parent[0][v as usize];
            up.push((p, v, w, via));
            v = p;
        }
        let mut nodes = vec![source];
        for &(from, to, w, via) in up.iter().rev() {
            self.ch.unpack(from, to, w, via, &mut nodes);
        }
        // Backward half: parents point from meet towards target.
        let mut v = meet;
        while v != target {
            let (p, w, via) = self.parent[1][v as usize];
            self.ch.unpack(v, p, w, via, &mut nodes);
            v = p;
        }
        Some(Route { travel_ms, nodes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;
    use crate::synthetic::{grid_city, random_graph};
    use crate::{dijkstra, Profile};

    fn check_route_is_real(graph: &Graph, profile: Profile, route: &Route) {
        let mut total = 0u64;
        for pair in route.nodes.windows(2) {
            let best = graph
                .out_edges(pair[0])
                .iter()
                .filter(|e| e.to == pair[1])
                .filter_map(|e| e.travel_ms(profile))
                .min()
                .unwrap_or_else(|| panic!("no edge {} -> {}", pair[0], pair[1]));
            total += best as u64;
        }
        assert_eq!(total, route.travel_ms, "route edges do not add up");
    }

    #[test]
    fn matches_dijkstra_on_random_graphs_all_pairs() {
        for seed in 0..20 {
            let g = random_graph(40, 120, seed);
            for modes in Profile::ALL {
                let ch = ContractionHierarchy::build(&g, modes);
                let mut q = ChQuery::new(&ch);
                for s in 0..40 {
                    let truth = dijkstra(&g, s, modes);
                    for t in 0..40 {
                        assert_eq!(
                            q.distance(s, t),
                            truth[t as usize],
                            "seed {seed} modes {modes:?} {s}->{t}"
                        );
                        if let Some(r) = q.route(s, t) {
                            assert_eq!(r.nodes.first(), Some(&s));
                            assert_eq!(r.nodes.last(), Some(&t));
                            check_route_is_real(&g, modes, &r);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn matches_dijkstra_on_grid_city() {
        let g = grid_city(30, 30, 3);
        let mut rng = Rng::new(9);
        for modes in Profile::ALL {
            let ch = ContractionHierarchy::build(&g, modes);
            let mut q = ChQuery::new(&ch);
            for _ in 0..30 {
                let s = rng.below(900) as NodeId;
                let truth = dijkstra(&g, s, modes);
                for _ in 0..10 {
                    let t = rng.below(900) as NodeId;
                    assert_eq!(q.distance(s, t), truth[t as usize]);
                    if let Some(r) = q.route(s, t) {
                        check_route_is_real(&g, modes, &r);
                    }
                }
            }
        }
    }

    #[test]
    fn custom_weights_reroute() {
        // Square 0-1-3 and 0-2-3; slowing 0->1 sends cars via 2.
        let e = |from, to| crate::EdgeSpec {
            from,
            to,
            length_m: 100.0,
            speed_mps: 10.0,
            modes: crate::Modes::CAR,
        };
        let g = Graph::from_edges(4, &[e(0, 1), e(1, 3), e(0, 2), e(2, 3)]);
        let mut w: Vec<u32> = g.edges().iter().map(|e| e.car_ms).collect();
        let slow = g.find_edge(0, 1, Profile::Car, None).unwrap();
        w[slow] = 60_000;
        let ch = ContractionHierarchy::build_with_weights(&g, Profile::Car, &w);
        let r = ChQuery::new(&ch).route(0, 3).unwrap();
        assert_eq!(r.nodes, vec![0, 2, 3]);
        assert_eq!(r.travel_ms, 20_000);
    }

    #[test]
    fn same_seed_builds_identical_hierarchy() {
        let g = random_graph(200, 800, 5);
        let a = ContractionHierarchy::build(&g, Profile::Car);
        let b = ContractionHierarchy::build(&g, Profile::Car);
        assert_eq!(a.rank, b.rank);
        assert_eq!(a.fwd, b.fwd);
        assert_eq!(a.bwd, b.bwd);
    }

    #[test]
    fn car_uses_expressway_walker_does_not() {
        let g = grid_city(41, 41, 1);
        let car = ContractionHierarchy::build(&g, Profile::Car);
        let walk = ContractionHierarchy::build(&g, Profile::Walk);
        // Along expressway row 20, from x=1 to x=39.
        let (s, t) = (20 * 41 + 1, 20 * 41 + 39);
        let car_route = ChQuery::new(&car).route(s, t).unwrap();
        let walk_route = ChQuery::new(&walk).route(s, t).unwrap();
        assert!(car_route.nodes.iter().all(|&n| n / 41 == 20));
        assert!(walk_route.nodes.iter().any(|&n| n / 41 != 20));
    }
}
