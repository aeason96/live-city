//! Benchmarks. Wall-clock time is allowed here (never inside the simulation).

use lc_network::rng::Rng;
use lc_network::synthetic::grid_city;
use lc_network::{dijkstra, ChQuery, ContractionHierarchy, NodeId, Profile};
use std::time::Instant;

pub fn routing(size: u32) {
    let graph = grid_city(size, size, 1);
    let n = graph.node_count();
    println!(
        "grid city {size}x{size}: {n} nodes, {} edges",
        graph.edge_count()
    );
    for (name, modes) in [
        ("walk", Profile::Walk),
        ("bike", Profile::Bike),
        ("car", Profile::Car),
    ] {
        let t = Instant::now();
        let ch = ContractionHierarchy::build(&graph, modes);
        let build = t.elapsed();

        let mut rng = Rng::new(2);
        let pairs: Vec<(NodeId, NodeId)> = (0..10_000)
            .map(|_| (rng.below(n as u64) as NodeId, rng.below(n as u64) as NodeId))
            .collect();
        let mut q = ChQuery::new(&ch);
        let t = Instant::now();
        let mut checksum = 0u64;
        for &(s, d) in &pairs {
            checksum = checksum.wrapping_add(q.distance(s, d).unwrap_or(0));
        }
        let per_query = t.elapsed() / pairs.len() as u32;

        let t = Instant::now();
        let truth = dijkstra(&graph, pairs[0].0, modes);
        let dijkstra_time = t.elapsed();
        assert_eq!(
            q.distance(pairs[0].0, pairs[0].1),
            truth[pairs[0].1 as usize]
        );

        println!(
            "{name:>4}: build {:.2?}, {} hierarchy edges, query {:.1?} avg, \
             full Dijkstra {:.2?} (checksum {checksum})",
            build,
            ch.edge_count(),
            per_query,
            dijkstra_time
        );
    }
}

/// Times the phases of two simulated days in a large synthetic city and
/// returns the slowest day in seconds.
pub fn day(households: u32) -> f64 {
    let t = Instant::now();
    let mut city = lc_sim::scenario::big_city(7, households);
    println!(
        "city: {} nodes, {} households, {} people, {} stops (built in {:.2?})",
        city.network.node_count(),
        city.population.household_count(),
        city.population.person_count(),
        city.timetable.stops.len(),
        t.elapsed()
    );
    let mut worst: f64 = 0.0;
    for d in 1..=2 {
        let t = Instant::now();
        let journeys = city.plan_and_route();
        let plan = t.elapsed();
        let t = Instant::now();
        let stats = city.drive_and_learn(&journeys).clone();
        let drive = t.elapsed();
        println!(
            "day {d}: {:.2?} total (plan + route {:.2?}, drive + learn {:.2?}); \
             {} trips, {} by car, congestion index {:.2}",
            plan + drive,
            plan,
            drive,
            city.trips.len(),
            stats.car_trips,
            stats.congestion_index()
        );
        worst = worst.max((plan + drive).as_secs_f64());
    }
    worst
}
