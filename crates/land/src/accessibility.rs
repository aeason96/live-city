//! Accessibility: how much of something can be reached from each place.
//!
//! Gravity form with exponential decay, the standard measure in land-use
//! and transport research:
//!
//! ```text
//! A_i = sum over j of O_j * exp(-t_ij / tau),   for t_ij <= cutoff
//! ```
//!
//! where `O_j` is the opportunity count at node `j` (jobs, shops, people)
//! and `t_ij` the shortest travel time by one profile. A plaza ringed by
//! shops, or a new tram stop, shows up directly as higher accessibility.

use lc_network::{Graph, NodeId, Profile};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Debug)]
pub struct AccessParams {
    pub profile: Profile,
    /// Decay time constant, ms: an opportunity `tau` away counts 37%.
    pub tau_ms: u64,
    /// Ignore anything further than this, ms.
    pub cutoff_ms: u64,
}

impl AccessParams {
    /// Walking: tau 10 min, cutoff 30 min.
    pub fn walk() -> AccessParams {
        AccessParams {
            profile: Profile::Walk,
            tau_ms: 10 * 60_000,
            cutoff_ms: 30 * 60_000,
        }
    }

    /// Driving: tau 15 min, cutoff 45 min.
    pub fn car() -> AccessParams {
        AccessParams {
            profile: Profile::Car,
            tau_ms: 15 * 60_000,
            cutoff_ms: 45 * 60_000,
        }
    }
}

/// A plain weighted directed graph for accessibility. Nodes `0..places`
/// are the street nodes searches start from; any node may stand for a
/// place (a model can copy the streets into layers, such as "has already
/// boarded a vehicle"), and other nodes stand for none, such as the
/// platforms of a transit line. Weights are generalised travel times, ms.
#[derive(Clone, Debug, Default)]
pub struct AccessGraph {
    /// Street nodes: sources, and the index space of opportunities.
    pub places: usize,
    /// The place each node stands for, or `NO_PLACE`.
    place: Vec<u32>,
    offsets: Vec<u32>,
    to: Vec<u32>,
    ms: Vec<u32>,
}

/// Marks a node that stands for no place.
pub const NO_PLACE: u32 = u32::MAX;

impl AccessGraph {
    /// Builds from `(from, to, ms)` edges over `nodes` nodes, of which the
    /// first `places` are street nodes and the rest stand for no place.
    /// Edge order does not matter.
    pub fn new(places: usize, nodes: usize, edges: Vec<(u32, u32, u32)>) -> AccessGraph {
        assert!(places <= nodes);
        let place = (0..nodes as u32)
            .map(|i| if (i as usize) < places { i } else { NO_PLACE })
            .collect();
        AccessGraph::with_places(places, place, edges)
    }

    /// Builds with an explicit place for every node (`NO_PLACE` for none).
    /// Node `i < places` must stand for place `i`.
    pub fn with_places(
        places: usize,
        place: Vec<u32>,
        mut edges: Vec<(u32, u32, u32)>,
    ) -> AccessGraph {
        let nodes = place.len();
        assert!(places <= nodes);
        assert!(
            (0..places).all(|i| place[i] == i as u32),
            "source nodes must stand for themselves"
        );
        assert!(place
            .iter()
            .all(|&p| p == NO_PLACE || (p as usize) < places));
        edges.sort_unstable();
        let mut offsets = vec![0u32; nodes + 1];
        for &(a, b, _) in &edges {
            assert!(
                (a as usize) < nodes && (b as usize) < nodes,
                "edge out of range"
            );
            offsets[a as usize + 1] += 1;
        }
        for i in 0..nodes {
            offsets[i + 1] += offsets[i];
        }
        AccessGraph {
            places,
            place,
            offsets,
            to: edges.iter().map(|e| e.1).collect(),
            ms: edges.iter().map(|e| e.2).collect(),
        }
    }

    /// The street edges `profile` may use, as `(from, to, ms)`.
    pub fn street_edges(graph: &Graph, profile: Profile) -> Vec<(u32, u32, u32)> {
        let mut edges = Vec::new();
        for u in 0..graph.node_count() as NodeId {
            for e in graph.out_edges(u) {
                if let Some(w) = e.travel_ms(profile) {
                    edges.push((u, e.to, w));
                }
            }
        }
        edges
    }

    /// The street network as one profile sees it.
    pub fn streets(graph: &Graph, profile: Profile) -> AccessGraph {
        let n = graph.node_count();
        AccessGraph::new(n, n, AccessGraph::street_edges(graph, profile))
    }

    pub fn node_count(&self) -> usize {
        self.offsets.len() - 1
    }

    /// Outgoing `(to, ms)` of node `u`.
    pub fn out(&self, u: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let (a, b) = (
            self.offsets[u as usize] as usize,
            self.offsets[u as usize + 1] as usize,
        );
        self.to[a..b]
            .iter()
            .copied()
            .zip(self.ms[a..b].iter().copied())
    }
}

/// Accessibility from every node to `opportunities` (indexed by node).
/// Runs one bounded Dijkstra per node, in parallel; deterministic.
pub fn accessibility(graph: &Graph, opportunities: &[f32], p: AccessParams) -> Vec<f32> {
    assert_eq!(opportunities.len(), graph.node_count());
    reach(
        &AccessGraph::streets(graph, p.profile),
        opportunities,
        p.tau_ms,
        p.cutoff_ms,
    )
}

/// Gravity accessibility from every street node of `graph` to
/// `opportunities` (indexed by place): one bounded Dijkstra per source, in
/// parallel; deterministic. Each place counts once, at the cheapest node
/// that stands for it.
pub fn reach(graph: &AccessGraph, opportunities: &[f32], tau_ms: u64, cutoff_ms: u64) -> Vec<f32> {
    let sources: Vec<u32> = (0..graph.places as u32).collect();
    reach_from(graph, &sources, opportunities, tau_ms, cutoff_ms)
}

/// [`reach`] from the given source nodes only, in their order: cheaper
/// when only a few places need it.
pub fn reach_from(
    graph: &AccessGraph,
    sources: &[u32],
    opportunities: &[f32],
    tau_ms: u64,
    cutoff_ms: u64,
) -> Vec<f32> {
    assert_eq!(opportunities.len(), graph.places);
    let n = graph.node_count();
    sources
        .par_iter()
        .copied()
        .map_init(
            || {
                (
                    vec![u64::MAX; n],
                    Vec::new(),
                    vec![false; graph.places],
                    Vec::new(),
                )
            },
            |(dist, touched, counted, counted_list), source| {
                for &t in touched.iter() {
                    dist[t as usize] = u64::MAX;
                }
                touched.clear();
                for &p in counted_list.iter() {
                    counted[p as usize] = false;
                }
                counted_list.clear();
                let mut heap = BinaryHeap::new();
                dist[source as usize] = 0;
                touched.push(source);
                heap.push(Reverse((0u64, source)));
                let mut total = 0.0f64;
                while let Some(Reverse((d, u))) = heap.pop() {
                    if d > dist[u as usize] {
                        continue;
                    }
                    let p = graph.place[u as usize];
                    if p != NO_PLACE && !counted[p as usize] {
                        counted[p as usize] = true;
                        counted_list.push(p);
                        let o = opportunities[p as usize];
                        if o > 0.0 {
                            total += o as f64 * (-(d as f64) / tau_ms as f64).exp();
                        }
                    }
                    for (to, w) in graph.out(u) {
                        let nd = d + w as u64;
                        if nd <= cutoff_ms && nd < dist[to as usize] {
                            if dist[to as usize] == u64::MAX {
                                touched.push(to);
                            }
                            dist[to as usize] = nd;
                            heap.push(Reverse((nd, to)));
                        }
                    }
                }
                total as f32
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_from_matches_reach_at_its_sources() {
        let g = grid_city(12, 12, 1);
        let access = AccessGraph::streets(&g, Profile::Walk);
        let mut rng = Rng::new(5);
        let opp: Vec<f32> = (0..g.node_count()).map(|_| rng.below(10) as f32).collect();
        let all = reach(&access, &opp, 600_000, 1_800_000);
        let sources = [7u32, 0, 99, 42];
        let some = reach_from(&access, &sources, &opp, 600_000, 1_800_000);
        for (k, &s) in sources.iter().enumerate() {
            assert_eq!(some[k], all[s as usize]);
        }
    }
    use lc_network::dijkstra;
    use lc_network::rng::Rng;
    use lc_network::synthetic::{grid_city, random_graph};

    fn brute(graph: &Graph, opp: &[f32], p: AccessParams) -> Vec<f32> {
        (0..graph.node_count() as NodeId)
            .map(|s| {
                dijkstra(graph, s, p.profile)
                    .iter()
                    .zip(opp)
                    .filter_map(|(d, &o)| {
                        d.filter(|&d| d <= p.cutoff_ms)
                            .map(|d| o as f64 * (-(d as f64) / p.tau_ms as f64).exp())
                    })
                    .sum::<f64>() as f32
            })
            .collect()
    }

    #[test]
    fn matches_brute_force() {
        for seed in 0..5 {
            let g = random_graph(60, 240, seed);
            let mut rng = Rng::new(seed);
            let opp: Vec<f32> = (0..60).map(|_| rng.below(10) as f32).collect();
            for p in [
                AccessParams::walk(),
                AccessParams::car(),
                AccessParams {
                    profile: Profile::Bike,
                    tau_ms: 60_000,
                    cutoff_ms: 120_000,
                },
            ] {
                let fast = accessibility(&g, &opp, p);
                let slow = brute(&g, &opp, p);
                for (a, b) in fast.iter().zip(&slow) {
                    assert!((a - b).abs() <= 1e-3 * b.abs().max(1.0), "{a} vs {b}");
                }
            }
        }
    }

    /// Reference: plain Dijkstra over an [`AccessGraph`].
    fn brute_on(g: &AccessGraph, opp: &[f32], tau: u64, cutoff: u64) -> Vec<f32> {
        (0..g.places as u32)
            .map(|s| {
                let mut dist = vec![u64::MAX; g.node_count()];
                let mut done = vec![false; g.node_count()];
                dist[s as usize] = 0;
                while let Some(u) = (0..g.node_count())
                    .filter(|&i| !done[i] && dist[i] != u64::MAX)
                    .min_by_key(|&i| dist[i])
                {
                    done[u] = true;
                    for (v, w) in g.out(u as u32) {
                        dist[v as usize] = dist[v as usize].min(dist[u] + w as u64);
                    }
                }
                let mut best = vec![u64::MAX; g.places];
                for (i, &d) in dist.iter().enumerate() {
                    let p = g.place[i];
                    if p != NO_PLACE {
                        best[p as usize] = best[p as usize].min(d);
                    }
                }
                (0..g.places)
                    .filter(|&i| best[i] <= cutoff)
                    .map(|i| opp[i] as f64 * (-(best[i] as f64) / tau as f64).exp())
                    .sum::<f64>() as f32
            })
            .collect()
    }

    #[test]
    fn extra_nodes_match_brute_force() {
        for seed in 0..5 {
            let g = random_graph(50, 200, seed);
            let mut edges = AccessGraph::street_edges(&g, Profile::Walk);
            // A fast line through ten random stops, on its own platform nodes.
            let mut rng = Rng::new(seed ^ 7);
            let stops: Vec<u32> = (0..10).map(|_| rng.below(50) as u32).collect();
            for (k, &s) in stops.iter().enumerate() {
                let platform = 50 + k as u32;
                edges.push((s, platform, 90_000));
                edges.push((platform, s, 0));
                if k + 1 < stops.len() {
                    edges.push((platform, platform + 1, 30_000));
                }
            }
            // A second layer of streets, reached only by riding: places
            // appear twice and must count once.
            let mut place: Vec<u32> = (0..50).collect();
            place.extend(std::iter::repeat_n(NO_PLACE, 10));
            place.extend(0..50);
            for (a, b, w) in AccessGraph::street_edges(&g, Profile::Walk) {
                edges.push((a + 60, b + 60, w));
            }
            for k in 0..10u32 {
                edges.push((50 + k, 60 + stops[k as usize], 0));
            }
            let ag = AccessGraph::with_places(50, place, edges);
            let opp: Vec<f32> = (0..50).map(|_| rng.below(10) as f32).collect();
            let fast = reach(&ag, &opp, 600_000, 1_800_000);
            let slow = brute_on(&ag, &opp, 600_000, 1_800_000);
            for (a, b) in fast.iter().zip(&slow) {
                assert!((a - b).abs() <= 1e-3 * b.abs().max(1.0), "{a} vs {b}");
            }
        }
    }

    #[test]
    fn centre_beats_edge() {
        let g = grid_city(21, 21, 1);
        let opp = vec![1.0; 21 * 21];
        let a = accessibility(&g, &opp, AccessParams::walk());
        let centre = a[10 * 21 + 10];
        let corner = a[0];
        assert!(centre > 2.0 * corner, "centre {centre} corner {corner}");
    }
}
