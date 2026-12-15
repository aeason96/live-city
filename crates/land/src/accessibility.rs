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

/// Accessibility from every node to `opportunities` (indexed by node).
/// Runs one bounded Dijkstra per node, in parallel; deterministic.
pub fn accessibility(graph: &Graph, opportunities: &[f32], p: AccessParams) -> Vec<f32> {
    assert_eq!(opportunities.len(), graph.node_count());
    let n = graph.node_count();
    (0..n as NodeId)
        .into_par_iter()
        .map_init(
            || (vec![u64::MAX; n], Vec::new()),
            |(dist, touched), source| {
                for &t in touched.iter() {
                    dist[t as usize] = u64::MAX;
                }
                touched.clear();
                let mut heap = BinaryHeap::new();
                dist[source as usize] = 0;
                touched.push(source);
                heap.push(Reverse((0u64, source)));
                let mut total = 0.0f64;
                while let Some(Reverse((d, u))) = heap.pop() {
                    if d > dist[u as usize] {
                        continue;
                    }
                    let o = opportunities[u as usize];
                    if o > 0.0 {
                        total += o as f64 * (-(d as f64) / p.tau_ms as f64).exp();
                    }
                    for e in graph.out_edges(u) {
                        let Some(w) = e.travel_ms(p.profile) else {
                            continue;
                        };
                        let nd = d + w as u64;
                        if nd <= p.cutoff_ms && nd < dist[e.to as usize] {
                            if dist[e.to as usize] == u64::MAX {
                                touched.push(e.to);
                            }
                            dist[e.to as usize] = nd;
                            heap.push(Reverse((nd, e.to)));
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
