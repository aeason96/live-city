//! Mode-aware, absolute accessibility: how many jobs, people and shops a
//! place can reach on foot, by transit and by car.
//!
//! All modes share one decay over *generalised* time, so a place a car
//! reaches in 10 minutes counts the same as one a tram reaches in 10
//! minutes, waiting included. Scores are absolute: a faster network raises
//! every place, a slower one lowers every place, and the gap between the
//! centre and the edge is whatever the network makes it. This is what lets
//! a city of expressways spread out (car access is nearly the same
//! everywhere) and a city of trams and short blocks concentrate (access
//! falls quickly with distance from stations and the centre).

use lc_agents::ChoiceParams;
use lc_land::{reach, reach_from, AccessGraph, NO_PLACE};
use lc_network::{Graph, Profile};
use lc_transit::{Time, Timetable};

/// Generalised-time decay: an opportunity 20 generalised minutes away
/// counts 37%.
pub const TAU_MS: u64 = 20 * 60_000;
/// Nothing beyond an hour of generalised time counts (it would add under
/// 5%).
pub const CUTOFF_MS: u64 = 60 * 60_000;
/// On-foot measures (customers, shops nearby) stop at 45 generalised
/// minutes: a half-hour walk.
pub const WALK_CUTOFF_MS: u64 = 45 * 60_000;
/// Waits are capped: people time their arrival at infrequent stops.
pub const MAX_WAIT_MS: Time = 20 * 60_000;
/// Morning peak, when access to jobs matters: 07:00 to 09:00.
pub const PEAK: (Time, Time) = (7 * 3_600_000, 9 * 3_600_000);
/// Reference amounts that score 1: about what the busiest streets of a
/// young town of 2,000 households reach. A big city's centre scores 2 to 3.
pub const REF_JOBS: f32 = 2_000.0;
pub const REF_PEOPLE: f32 = 2_000.0;
pub const REF_RETAIL_M2: f32 = 10_000.0;
/// Park area that scores 1 in parks within a walk: a half-hectare park
/// right by the door.
pub const REF_PARK_M2: f32 = 5_000.0;
/// Parks are enjoyed close to home: one 6 generalised minutes' walk away
/// counts 37%, and none beyond 20 minutes counts.
pub const PARK_TAU_MS: u64 = 6 * 60_000;
pub const PARK_CUTOFF_MS: u64 = 20 * 60_000;
/// Floor area of schools, libraries and clinics that scores 1 in services
/// within a walk: a school of 2,000 m² by the door. Families walk further
/// for them than to a park: one 10 generalised minutes away counts 37%,
/// and none beyond 30 minutes counts.
pub const REF_SERVICE_M2: f32 = 2_000.0;
pub const SERVICE_TAU_MS: u64 = 10 * 60_000;
pub const SERVICE_CUTOFF_MS: u64 = 30 * 60_000;
/// Share of adults with a car to drive before anyone has moved in.
pub const DEFAULT_CAR_SHARE: f32 = 0.6;
/// Cars per household before anyone has moved in.
pub const DEFAULT_CARS_PER_HOUSEHOLD: f32 = 1.0;
/// Household income assumed before anyone has moved in.
pub const DEFAULT_INCOME: f64 = 60_000.0;

/// How a typical traveller weighs each part of a trip, in generalised
/// milliseconds: the same weights, fares and prices the mode-choice model
/// uses, so a fare rise or a parking charge moves accessibility exactly as
/// it moves people's choices.
#[derive(Clone, Copy, Debug)]
pub struct TripCosts {
    /// Multiplier on walking time for a trip made entirely on foot.
    pub walk_weight: f64,
    /// Multiplier on walking time to, from and between stops.
    pub access_walk_weight: f64,
    /// Multiplier on waiting time.
    pub wait_weight: f64,
    /// First boarding: comfort constant plus the fare, in time.
    pub first_boarding_ms: u32,
    /// Each later boarding: the transfer penalty.
    pub transfer_ms: u32,
    /// Multiplier on driving time: time plus fuel and wear, in time.
    pub car_time_factor: f64,
    /// Per car trip: parking search, parking charge and constant, in time.
    pub car_trip_ms: u64,
}

impl TripCosts {
    /// From the mode-choice parameters and a value of time (money per
    /// minute).
    pub fn new(c: &ChoiceParams, vot_per_min: f64) -> TripCosts {
        let min = 60_000.0;
        let vot = vot_per_min.max(0.05);
        TripCosts {
            walk_weight: c.walk_trip_weight,
            access_walk_weight: c.access_walk_weight,
            wait_weight: c.wait_weight,
            first_boarding_ms: ((c.constant_transit + c.transit_fare / vot) * min) as u32,
            transfer_ms: (c.transfer_penalty * min) as u32,
            car_time_factor: 1.0 + c.car_cost_per_hour / 60.0 / vot,
            car_trip_ms: ((c.parking_search_min + c.constant_car + c.parking_price / vot) * min)
                as u64,
        }
    }
}

fn weighted(edges: Vec<(u32, u32, u32)>, factor: f64) -> Vec<(u32, u32, u32)> {
    edges
        .into_iter()
        .map(|(a, b, w)| (a, b, (w as f64 * factor).round() as u32))
        .collect()
}

/// Walking plus every transit route, as a frequency-based graph in two
/// layers of streets: before boarding (walking, as on a walk trip) and
/// after a first ride (walking to and between stops). Each route gets a
/// platform node per stop: boarding costs the weighted wait plus the fare
/// and comfort constant the first time, or the transfer penalty after
/// that; riding costs the scheduled hop; alighting is free.
pub fn transit_graph(network: &Graph, timetable: &Timetable, costs: &TripCosts) -> AccessGraph {
    let n = network.node_count() as u32;
    let walk = AccessGraph::street_edges(network, Profile::Walk);
    let mut edges = weighted(walk.clone(), costs.walk_weight);
    let mut place: Vec<u32> = (0..n).collect();
    let mut platforms = Vec::new();
    for r in 0..timetable.routes.len() {
        let Some(service) = timetable.service(r as u32, PEAK.0, PEAK.1) else {
            continue;
        };
        platforms.push((r, service));
    }
    if platforms.is_empty() {
        return AccessGraph::with_places(n as usize, place, edges);
    }
    // Layer B: the streets again, after a ride.
    let after = n;
    place.extend(0..n);
    for (a, b, w) in weighted(walk, costs.access_walk_weight) {
        edges.push((a + after, b + after, w));
    }
    let mut next = 2 * n;
    for (r, service) in platforms {
        let wait = (service.headway_ms as f64 / 2.0).min(MAX_WAIT_MS as f64) * costs.wait_weight;
        let stops = &timetable.routes[r].stops;
        for (k, &stop) in stops.iter().enumerate() {
            let street = timetable.stops[stop as usize].node;
            let platform = next + k as u32;
            edges.push((street, platform, wait as u32 + costs.first_boarding_ms));
            edges.push((street + after, platform, wait as u32 + costs.transfer_ms));
            edges.push((platform, street + after, 0));
            if k + 1 < stops.len() {
                edges.push((platform, platform + 1, service.hop_ms[k] as u32));
            }
            place.push(NO_PLACE);
        }
        next += stops.len() as u32;
    }
    AccessGraph::with_places(n as usize, place, edges)
}

/// Raw accessibility to `opportunities` without a car: walking and transit.
pub fn without_car(transit: &AccessGraph, opportunities: &[f32]) -> Vec<f32> {
    reach(transit, opportunities, TAU_MS, CUTOFF_MS)
}

/// Raw accessibility to `opportunities` by car, door to door. `car_ms` is
/// the expected driving time per edge (learned congestion), or empty for
/// free flow.
pub fn by_car(
    network: &Graph,
    car_ms: &[u32],
    costs: &TripCosts,
    opportunities: &[f32],
) -> Vec<f32> {
    let mut edges = Vec::new();
    for u in 0..network.node_count() as u32 {
        for i in network.edge_range(u) {
            let e = network.edge(i);
            if let Some(free) = e.travel_ms(Profile::Car) {
                let ms = car_ms.get(i).copied().unwrap_or(free);
                edges.push((u, e.to, (ms as f64 * costs.car_time_factor).round() as u32));
            }
        }
    }
    let n = network.node_count();
    let graph = AccessGraph::new(n, n, edges);
    let per_trip = (-(costs.car_trip_ms as f64) / TAU_MS as f64).exp() as f32;
    reach(
        &graph,
        opportunities,
        TAU_MS,
        CUTOFF_MS.saturating_sub(costs.car_trip_ms),
    )
    .into_iter()
    .map(|a| a * per_trip)
    .collect()
}

/// Raw accessibility to `opportunities` on foot only.
pub fn on_foot(network: &Graph, costs: &TripCosts, opportunities: &[f32]) -> Vec<f32> {
    let n = network.node_count();
    let edges = weighted(
        AccessGraph::street_edges(network, Profile::Walk),
        costs.walk_weight,
    );
    reach(
        &AccessGraph::new(n, n, edges),
        opportunities,
        TAU_MS,
        CUTOFF_MS,
    )
}

/// Raw park area within a short walk of each node (see [`PARK_TAU_MS`]).
pub fn parks_on_foot(network: &Graph, costs: &TripCosts, park_m2: &[f32]) -> Vec<f32> {
    let n = network.node_count();
    let edges = weighted(
        AccessGraph::street_edges(network, Profile::Walk),
        costs.walk_weight,
    );
    reach(
        &AccessGraph::new(n, n, edges),
        park_m2,
        PARK_TAU_MS,
        PARK_CUTOFF_MS,
    )
}

/// Raw civic floor area within a walk of each node (see [`SERVICE_TAU_MS`]).
pub fn services_on_foot(network: &Graph, costs: &TripCosts, floor_m2: &[f32]) -> Vec<f32> {
    let n = network.node_count();
    let edges = weighted(
        AccessGraph::street_edges(network, Profile::Walk),
        costs.walk_weight,
    );
    reach(
        &AccessGraph::new(n, n, edges),
        floor_m2,
        SERVICE_TAU_MS,
        SERVICE_CUTOFF_MS,
    )
}

/// Civic floor area each household at a node can count on, m²: a
/// two-step floating catchment. Each building's floor is first shared
/// among the households within a walk of it (nearer ones weighing more,
/// see [`SERVICE_TAU_MS`]), then each node adds up its shares of the
/// buildings it can walk to, with the same weights. A school crowded by
/// the households around it serves each of them less.
pub fn services_per_household(
    network: &Graph,
    costs: &TripCosts,
    floor_m2: &[f32],
    households: &[f32],
) -> Vec<f32> {
    let n = network.node_count();
    let edges = weighted(
        AccessGraph::street_edges(network, Profile::Walk),
        costs.walk_weight,
    );
    let graph = AccessGraph::new(n, n, edges);
    let sites: Vec<u32> = (0..n as u32)
        .filter(|&i| floor_m2[i as usize] > 0.0)
        .collect();
    let demand = reach_from(
        &graph,
        &sites,
        households,
        SERVICE_TAU_MS,
        SERVICE_CUTOFF_MS,
    );
    let mut share = vec![0f32; n];
    for (&site, &d) in sites.iter().zip(&demand) {
        share[site as usize] = floor_m2[site as usize] / d.max(1.0);
    }
    reach(&graph, &share, SERVICE_TAU_MS, SERVICE_CUTOFF_MS)
}

/// Maps a raw accessibility onto the scale rents use. Logarithmic, since
/// each doubling of reachable opportunities is worth about the same, and
/// anchored to fixed amounts (`reference` scores 1) rather than to the
/// best place in town, so the score means the same thing in every city.
pub fn score(raw: f32, reference: f32) -> f32 {
    (1.0 + raw / reference * (std::f32::consts::E - 1.0)).ln()
}

/// The raw accessibility a [`score`] stands for.
pub fn unscore(score: f32, reference: f32) -> f32 {
    reference * (score.exp() - 1.0) / (std::f32::consts::E - 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::synthetic::grid_city;
    use lc_transit::Vehicle;

    #[test]
    fn score_is_absolute_and_monotone() {
        assert_eq!(score(0.0, 100.0), 0.0);
        assert!((score(100.0, 100.0) - 1.0).abs() < 1e-6);
        assert!(score(200.0, 100.0) > 1.0);
        assert!(score(50.0, 100.0) < score(60.0, 100.0));
    }

    #[test]
    fn prices_cut_car_access() {
        let g = grid_city(11, 11, 1);
        let jobs = vec![10.0; 121];
        let cheap = TripCosts::new(&ChoiceParams::default(), 0.25);
        let dear = TripCosts::new(
            &ChoiceParams {
                parking_price: 8.0,
                car_cost_per_hour: 30.0,
                ..ChoiceParams::default()
            },
            0.25,
        );
        let a = by_car(&g, &[], &cheap, &jobs);
        let b = by_car(&g, &[], &dear, &jobs);
        assert!(a.iter().zip(&b).all(|(a, b)| b < a));
        // Congestion (slower expected driving) cuts it too.
        let slow = vec![1_000_000; g.edge_count()];
        let c = by_car(&g, &slow, &cheap, &jobs);
        assert!(a.iter().zip(&c).all(|(a, c)| c < a));
    }

    #[test]
    fn a_tram_raises_access_along_its_line_only() {
        // 21 x 21 grid, 100 m blocks; jobs at the east end.
        let g = grid_city(21, 21, 1);
        let n = g.node_count();
        let jobs: Vec<f32> = (0..n)
            .map(|i| if i % 21 == 20 { 100.0 } else { 0.0 })
            .collect();
        let costs = TripCosts::new(&ChoiceParams::default(), 0.25);
        let walk = without_car(&transit_graph(&g, &Timetable::default(), &costs), &jobs);
        let mut tt = Timetable::default();
        // A tram along row 10, west to east, every 5 min, 1 min per stop.
        let stops: Vec<u32> = (0..21)
            .step_by(4)
            .map(|x| tt.add_stop("s", (10 * 21 + x) as u32))
            .collect();
        let hops = vec![60_000; stops.len() - 1];
        tt.add_frequency_line(
            "T",
            Vehicle::Tram,
            &stops,
            &hops,
            20_000,
            300_000,
            6 * 3_600_000,
            10 * 3_600_000,
        );
        let tram = without_car(&transit_graph(&g, &tt, &costs), &jobs);
        let on_line = 10 * 21;
        // Row 0, next to the jobs: walking there directly is quicker.
        let far = 19;
        assert!(
            tram[on_line] > 1.2 * walk[on_line],
            "{} vs {}",
            tram[on_line],
            walk[on_line]
        );
        assert!(
            (tram[far] / walk[far] - 1.0).abs() < 0.05,
            "{} vs {}",
            tram[far],
            walk[far]
        );
        // Transit never makes a place worse off than walking.
        for (t, w) in tram.iter().zip(&walk) {
            assert!(*t >= *w * 0.9999);
        }
    }
}
