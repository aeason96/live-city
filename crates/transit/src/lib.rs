//! Public transit: stops, lines, timetables and the RAPTOR router.
//!
//! RAPTOR (Round-bAsed Public Transit Optimized Router, Delling et al.)
//! works round by round: round `k` finds the earliest arrival at every stop
//! using at most `k` vehicles. It needs no preprocessing, so timetables can
//! change every simulated day (new lines, frequencies) at no cost.
//!
//! Walking access to the first stop and from the last stop is computed by
//! the caller with the walking contraction hierarchy; this crate handles
//! the in-vehicle part plus short transfer walks between nearby stops.

use lc_network::NodeId;

/// Index of a stop in a [`Timetable`].
pub type StopId = u32;
/// Index of a route (a stop pattern served by trips) in a [`Timetable`].
pub type RouteId = u32;
/// Milliseconds since the start of the simulated day.
pub type Time = u64;

pub const NEVER: Time = Time::MAX;

/// What kind of vehicle serves a route. Affects comfort weighting in mode
/// choice and how the viewer draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Vehicle {
    Bus,
    Tram,
    Metro,
    Rail,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stop {
    pub name: String,
    /// Network node where passengers enter and leave the stop on foot.
    pub node: NodeId,
}

/// A sequence of stops served by trips that never overtake each other.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Route {
    pub name: String,
    pub vehicle: Vehicle,
    pub stops: Vec<StopId>,
    /// `trips[t][i]` = (arrival, departure) of trip `t` at `stops[i]`.
    /// Trips are sorted by departure from the first stop.
    pub trips: Vec<Vec<(Time, Time)>>,
    /// The way vehicles run between stops: `path[i]` lists the network
    /// nodes from `stops[i]` to `stops[i + 1]`, both included. Empty when
    /// the route runs straight from stop to stop (metro, rail, or routes
    /// built without a street path).
    pub path: Vec<Vec<NodeId>>,
    /// The route its vehicles turn round onto at the last stop, for a line
    /// that runs both ways: they lay over at the terminus between the two.
    pub returns: Option<RouteId>,
}

/// One leg of a transit journey.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leg {
    Ride {
        route: RouteId,
        trip: u32,
        from: StopId,
        to: StopId,
        depart: Time,
        arrive: Time,
    },
    Walk {
        from: StopId,
        to: StopId,
        duration: Time,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journey {
    pub arrive: Time,
    pub legs: Vec<Leg>,
}

impl Journey {
    pub fn rides(&self) -> usize {
        self.legs
            .iter()
            .filter(|l| matches!(l, Leg::Ride { .. }))
            .count()
    }
}

/// All transit service for one simulated day.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Timetable {
    pub stops: Vec<Stop>,
    pub routes: Vec<Route>,
    /// Walking transfers between nearby stops: `transfers[s]` = (to, ms).
    pub transfers: Vec<Vec<(StopId, Time)>>,
    /// Routes serving each stop, with the stop's index in that route.
    stop_routes: Vec<Vec<(RouteId, u32)>>,
}

impl Timetable {
    pub fn add_stop(&mut self, name: &str, node: NodeId) -> StopId {
        self.stops.push(Stop {
            name: name.to_string(),
            node,
        });
        self.transfers.push(Vec::new());
        self.stop_routes.push(Vec::new());
        (self.stops.len() - 1) as StopId
    }

    /// Adds a two-way walking transfer between stops.
    pub fn add_transfer(&mut self, a: StopId, b: StopId, walk_ms: Time) {
        self.transfers[a as usize].push((b, walk_ms));
        self.transfers[b as usize].push((a, walk_ms));
    }

    /// Adds a route with explicit trips. Trips are sorted by first departure.
    ///
    /// # Panics
    /// If a trip's length differs from the stop count, times go backwards,
    /// or two trips overtake each other.
    pub fn add_route(
        &mut self,
        name: &str,
        vehicle: Vehicle,
        stops: Vec<StopId>,
        mut trips: Vec<Vec<(Time, Time)>>,
    ) -> RouteId {
        trips.sort_by_key(|t| t[0].1);
        for t in &trips {
            assert_eq!(t.len(), stops.len(), "trip length must match stops");
            for w in t.windows(2) {
                assert!(w[0].0 <= w[0].1 && w[0].1 <= w[1].0, "times go backwards");
            }
        }
        for pair in trips.windows(2) {
            for (i, (a, b)) in pair[0].iter().zip(&pair[1]).enumerate() {
                assert!(a.1 <= b.1, "trips overtake at stop {i}");
            }
        }
        let id = self.routes.len() as RouteId;
        for (i, &s) in stops.iter().enumerate() {
            self.stop_routes[s as usize].push((id, i as u32));
        }
        self.routes.push(Route {
            name: name.to_string(),
            vehicle,
            stops,
            trips,
            path: Vec::new(),
            returns: None,
        });
        id
    }

    /// Sets the way `route` runs between its stops (see [`Route::path`]).
    ///
    /// # Panics
    /// If there is not one hop per pair of consecutive stops, or a hop does
    /// not start and end at its stops' nodes.
    pub fn set_path(&mut self, route: RouteId, path: Vec<Vec<NodeId>>) {
        let r = &self.routes[route as usize];
        assert_eq!(path.len() + 1, r.stops.len(), "one hop per pair of stops");
        for (i, hop) in path.iter().enumerate() {
            let (a, b) = (
                self.stops[r.stops[i] as usize].node,
                self.stops[r.stops[i + 1] as usize].node,
            );
            assert!(
                hop.len() >= 2 && hop[0] == a && hop[hop.len() - 1] == b,
                "hop {i} must run from its stop to the next"
            );
        }
        self.routes[route as usize].path = path;
    }

    /// Adds a line running in both directions at a fixed headway.
    ///
    /// `run_ms[i]` is the in-vehicle time from `stops[i]` to `stops[i + 1]`;
    /// each stop adds `dwell_ms`. Trips leave each terminus every
    /// `headway_ms` from `first` until `last` inclusive. Returns the two
    /// route ids (forward, backward).
    #[allow(clippy::too_many_arguments)]
    pub fn add_frequency_line(
        &mut self,
        name: &str,
        vehicle: Vehicle,
        stops: &[StopId],
        run_ms: &[Time],
        dwell_ms: Time,
        headway_ms: Time,
        first: Time,
        last: Time,
    ) -> (RouteId, RouteId) {
        assert_eq!(run_ms.len() + 1, stops.len());
        assert!(headway_ms > 0);
        let make = |stops: &[StopId], runs: &[Time]| -> Vec<Vec<(Time, Time)>> {
            let mut trips = Vec::new();
            let mut start = first;
            while start <= last {
                let mut t = start;
                let mut times = Vec::with_capacity(stops.len());
                for i in 0..stops.len() {
                    let arrive = t;
                    let depart = if i == 0 { t } else { t + dwell_ms };
                    times.push((arrive, depart));
                    if i < runs.len() {
                        t = depart + runs[i];
                    }
                }
                trips.push(times);
                start += headway_ms;
            }
            trips
        };
        let fwd_trips = make(stops, run_ms);
        let rev_stops: Vec<StopId> = stops.iter().rev().copied().collect();
        let rev_runs: Vec<Time> = run_ms.iter().rev().copied().collect();
        let bwd_trips = make(&rev_stops, &rev_runs);
        let a = self.add_route(name, vehicle, stops.to_vec(), fwd_trips);
        let b = self.add_route(name, vehicle, rev_stops, bwd_trips);
        self.routes[a as usize].returns = Some(b);
        self.routes[b as usize].returns = Some(a);
        (a, b)
    }

    /// Every vehicle in service at time `t`, by its schedule: the route,
    /// the index `i` of the stop it last served, and how far it is towards
    /// stop `i + 1` (0 while dwelling at stop `i`).
    pub fn vehicles_at(&self, t: Time) -> Vec<VehicleAt> {
        self.vehicles_slowed(t, 1)
    }

    /// Vehicles as a viewer shows them in slow motion: every `slow`-th trip
    /// of each route, each leaving on time but running `slow` times slower,
    /// so at `t` it is where it really was at `start + (t - start) / slow`.
    /// Showing one trip in `slow` keeps the true number of vehicles on a
    /// line at any moment; each just moves slower.
    pub fn vehicles_slowed(&self, t: Time, slow: u32) -> Vec<VehicleAt> {
        let slow = slow.max(1) as Time;
        let mut out = Vec::new();
        for (r, route) in self.routes.iter().enumerate() {
            for trip in route.trips.iter().step_by(slow as usize) {
                let (start, end) = (trip[0].0, trip[trip.len() - 1].0);
                if t < start {
                    continue;
                }
                let t = start + (t - start) / slow;
                if t >= end {
                    continue;
                }
                // Last stop the vehicle has arrived at.
                let i = trip.partition_point(|&(arrive, _)| arrive <= t) - 1;
                let (_, depart) = trip[i];
                let fraction = if t < depart {
                    0.0
                } else {
                    let next = trip[i + 1].0;
                    (t - depart) as f32 / (next - depart).max(1) as f32
                };
                out.push(VehicleAt {
                    route: r as RouteId,
                    stop_index: i as u32,
                    fraction,
                    bay: None,
                });
            }
        }
        self.layovers(t, slow, &mut out);
        out
    }

    /// Vehicles standing at a terminus at `t`, waiting to leave on a trip
    /// (see [`VehicleAt::bay`]). A vehicle that ends a trip turns round onto
    /// the line's other direction: it takes the first departure from that
    /// terminus at least [`MIN_LAYOVER_MS`] after it arrived, and stands
    /// there until then. A departure no vehicle arrives in time for is run
    /// by one that pulls out of the depot [`DEPOT_MS`] early; a vehicle
    /// left without a trip stands that long before pulling in. So vehicles
    /// appear and disappear only at termini, never mid-line. `slow` as in
    /// [`Timetable::vehicles_slowed`]: arrivals come that much later and
    /// breaks last that much longer.
    fn layovers(&self, t: Time, slow: Time, out: &mut Vec<VehicleAt>) {
        for (r, route) in self.routes.iter().enumerate() {
            // Departures from this route's first stop, in order.
            let departs: Vec<Time> = route
                .trips
                .iter()
                .step_by(slow as usize)
                .map(|trip| trip[0].1)
                .collect();
            // Vehicles arriving there at the end of the other direction.
            let mut arrives: Vec<Time> = route
                .returns
                .map(|q| {
                    self.routes[q as usize]
                        .trips
                        .iter()
                        .step_by(slow as usize)
                        .map(|trip| {
                            let (start, end) = (trip[0].0, trip[trip.len() - 1].0);
                            start + (end - start) * slow
                        })
                        .collect()
                })
                .unwrap_or_default();
            arrives.sort_unstable();
            // Breaks stretch with everything else in slow motion.
            let (min_layover, depot) = (MIN_LAYOVER_MS * slow, DEPOT_MS * slow);
            // When each vehicle standing here came and when it leaves.
            let mut stands: Vec<(Time, Time)> = Vec::new();
            let mut next = 0;
            for &d in &departs {
                if next < arrives.len() && arrives[next] + min_layover <= d {
                    stands.push((arrives[next], d));
                    next += 1;
                } else {
                    stands.push((d.saturating_sub(depot), d));
                }
            }
            for &a in &arrives[next..] {
                stands.push((a, a + depot));
            }
            // Bays fill in order of arrival.
            stands.sort_unstable();
            let mut bay = 0;
            for &(from, until) in &stands {
                if from <= t && t < until {
                    out.push(VehicleAt {
                        route: r as RouteId,
                        stop_index: 0,
                        fraction: 0.0,
                        bay: Some(bay),
                    });
                    bay += 1;
                }
            }
        }
    }
}

/// Typical service on one route over a time window, for frequency-based
/// models such as accessibility: how often it runs and how long each hop
/// takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// Mean time between departures from the first stop, ms.
    pub headway_ms: Time,
    /// `hop_ms[i]`: departure from `stops[i]` to departure from
    /// `stops[i + 1]` (riding plus dwelling), on the first trip in the window.
    pub hop_ms: Vec<Time>,
}

impl Timetable {
    /// The service `route` runs with first-stop departures in `from..to`.
    /// `None` if fewer than two trips leave in the window.
    pub fn service(&self, route: RouteId, from: Time, to: Time) -> Option<Service> {
        let route = &self.routes[route as usize];
        let trips: Vec<&Vec<(Time, Time)>> = route
            .trips
            .iter()
            .filter(|t| (from..to).contains(&t[0].1))
            .collect();
        if trips.len() < 2 || route.stops.len() < 2 {
            return None;
        }
        let first = trips[0];
        let span = trips[trips.len() - 1][0].1 - first[0].1;
        let headway_ms = span / (trips.len() as Time - 1);
        let hop_ms = first.windows(2).map(|w| w[1].1 - w[0].1).collect();
        Some(Service { headway_ms, hop_ms })
    }
}

/// A transit vehicle's scheduled position, from [`Timetable::vehicles_at`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleAt {
    pub route: RouteId,
    /// Index into the route's stops of the stop last served.
    pub stop_index: u32,
    /// Share of the way to the next stop, 0..1.
    pub fraction: f32,
    /// `Some(k)` for a vehicle standing at the route's first stop, the
    /// terminus, before it leaves: the `k`-th of those standing there now,
    /// in order of arrival. `None` while in service.
    pub bay: Option<u32>,
}

/// Shortest time a vehicle stands at a terminus between trips, ms: the
/// driver's break and recovery time.
pub const MIN_LAYOVER_MS: Time = 3 * 60_000;
/// Time a vehicle stands at a terminus after pulling out of the depot
/// before its first trip, or after its last before pulling in, ms.
pub const DEPOT_MS: Time = 5 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Label {
    None,
    Source,
    /// Same arrival as the previous round.
    Inherited,
    Ride {
        route: RouteId,
        trip: u32,
        board_idx: u32,
        alight_idx: u32,
    },
    Walk {
        from: StopId,
        duration: Time,
    },
}

/// Reusable RAPTOR state for one timetable.
pub struct Raptor<'a> {
    tt: &'a Timetable,
    max_rounds: usize,
    arrival: Vec<Vec<Time>>,
    label: Vec<Vec<Label>>,
    best: Vec<Time>,
}

impl<'a> Raptor<'a> {
    /// `max_rides` = the most vehicles a journey may use (transfers + 1).
    pub fn new(tt: &'a Timetable, max_rides: usize) -> Raptor<'a> {
        let n = tt.stops.len();
        Raptor {
            tt,
            max_rounds: max_rides,
            arrival: vec![vec![NEVER; n]; max_rides + 1],
            label: vec![vec![Label::None; n]; max_rides + 1],
            best: vec![NEVER; n],
        }
    }

    /// Runs a search from several source stops, each reached at its own
    /// time (departure time plus the walk to that stop). Afterwards use
    /// [`Raptor::arrival`] and [`Raptor::journey`].
    pub fn run(&mut self, sources: &[(StopId, Time)]) {
        let n = self.tt.stops.len();
        for k in 0..=self.max_rounds {
            self.arrival[k].fill(NEVER);
            self.label[k].fill(Label::None);
        }
        self.best.fill(NEVER);

        let mut marked = vec![false; n];
        for &(s, t) in sources {
            if t < self.arrival[0][s as usize] {
                self.arrival[0][s as usize] = t;
                self.label[0][s as usize] = Label::Source;
                self.best[s as usize] = t;
                marked[s as usize] = true;
            }
        }
        self.relax_transfers(0, &mut marked);

        for k in 1..=self.max_rounds {
            // Start from the previous round's arrivals.
            let (prev, cur) = self.arrival.split_at_mut(k);
            cur[0].copy_from_slice(&prev[k - 1]);
            for s in 0..n {
                if self.label[k - 1][s] != Label::None {
                    self.label[k][s] = Label::Inherited;
                }
            }

            // Collect routes to scan, each from its earliest marked stop.
            let mut queue: Vec<(RouteId, u32)> = Vec::new();
            for (s, _) in marked.iter().enumerate().filter(|(_, m)| **m) {
                for &(r, idx) in &self.tt.stop_routes[s] {
                    match queue.iter_mut().find(|q| q.0 == r) {
                        Some(q) => q.1 = q.1.min(idx),
                        None => queue.push((r, idx)),
                    }
                }
            }
            marked.fill(false);
            if queue.is_empty() {
                break;
            }
            queue.sort_unstable();

            for (r, start) in queue {
                self.scan_route(k, r, start as usize, &mut marked);
            }
            self.relax_transfers(k, &mut marked);
        }
    }

    fn scan_route(&mut self, k: usize, r: RouteId, start: usize, marked: &mut [bool]) {
        let route = &self.tt.routes[r as usize];
        let mut trip: Option<usize> = None;
        let mut board_idx = 0usize;
        for i in start..route.stops.len() {
            let s = route.stops[i] as usize;
            if let Some(t) = trip {
                let arrive = route.trips[t][i].0;
                if arrive < self.best[s] {
                    self.arrival[k][s] = arrive;
                    self.best[s] = arrive;
                    self.label[k][s] = Label::Ride {
                        route: r,
                        trip: t as u32,
                        board_idx: board_idx as u32,
                        alight_idx: i as u32,
                    };
                    marked[s] = true;
                }
            }
            let ready = self.arrival[k - 1][s];
            if ready == NEVER {
                continue;
            }
            let can_catch_earlier = match trip {
                None => true,
                Some(t) => ready <= route.trips[t][i].1,
            };
            if can_catch_earlier {
                // Earliest trip departing stop i at or after `ready`.
                let first = route.trips.partition_point(|tr| tr[i].1 < ready);
                if first < route.trips.len() && trip.is_none_or(|t| first < t) {
                    trip = Some(first);
                    board_idx = i;
                }
            }
        }
    }

    /// Walks from every stop improved this round to nearby stops. Walks may
    /// chain (A -> B -> C), so transfers need not be transitively closed.
    fn relax_transfers(&mut self, k: usize, marked: &mut [bool]) {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let mut heap: BinaryHeap<Reverse<(Time, StopId)>> = marked
            .iter()
            .enumerate()
            .filter(|(_, m)| **m)
            .map(|(s, _)| Reverse((self.arrival[k][s], s as StopId)))
            .collect();
        while let Some(Reverse((t0, from))) = heap.pop() {
            if t0 > self.arrival[k][from as usize] {
                continue;
            }
            for &(to, walk) in &self.tt.transfers[from as usize] {
                let t = t0 + walk;
                if t < self.best[to as usize] {
                    self.arrival[k][to as usize] = t;
                    self.best[to as usize] = t;
                    self.label[k][to as usize] = Label::Walk {
                        from,
                        duration: walk,
                    };
                    marked[to as usize] = true;
                    heap.push(Reverse((t, to)));
                }
            }
        }
    }

    /// Earliest arrival at `stop` found by the last [`Raptor::run`].
    pub fn arrival(&self, stop: StopId) -> Option<Time> {
        let t = self.best[stop as usize];
        (t != NEVER).then_some(t)
    }

    /// The journey to `stop` using the fewest rides among those that reach
    /// it at the earliest time.
    pub fn journey(&self, stop: StopId) -> Option<Journey> {
        let arrive = self.arrival(stop)?;
        let mut k = (0..=self.max_rounds)
            .find(|&k| self.arrival[k][stop as usize] == arrive)
            .expect("best arrival comes from some round");
        let mut legs = Vec::new();
        let mut s = stop;
        loop {
            match self.label[k][s as usize] {
                Label::Source => break,
                Label::Inherited => k -= 1,
                Label::Walk { from, duration } => {
                    legs.push(Leg::Walk {
                        from,
                        to: s,
                        duration,
                    });
                    s = from;
                }
                Label::Ride {
                    route,
                    trip,
                    board_idx,
                    alight_idx,
                } => {
                    let r = &self.tt.routes[route as usize];
                    let from = r.stops[board_idx as usize];
                    legs.push(Leg::Ride {
                        route,
                        trip,
                        from,
                        to: s,
                        depart: r.trips[trip as usize][board_idx as usize].1,
                        arrive: r.trips[trip as usize][alight_idx as usize].0,
                    });
                    s = from;
                    k -= 1;
                }
                Label::None => unreachable!("broken RAPTOR labels"),
            }
        }
        legs.reverse();
        Some(Journey { arrive, legs })
    }
}

/// Reference earliest-arrival search (unlimited transfers), used as the test
/// oracle. Dijkstra over stops: transit earliest arrival is FIFO, so a
/// label-setting search is exact.
pub fn earliest_arrival_reference(tt: &Timetable, sources: &[(StopId, Time)]) -> Vec<Time> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let mut best = vec![NEVER; tt.stops.len()];
    let mut heap = BinaryHeap::new();
    for &(s, t) in sources {
        if t < best[s as usize] {
            best[s as usize] = t;
            heap.push(Reverse((t, s)));
        }
    }
    while let Some(Reverse((t, s))) = heap.pop() {
        if t > best[s as usize] {
            continue;
        }
        let mut relax = |to: StopId, at: Time, heap: &mut BinaryHeap<Reverse<(Time, StopId)>>| {
            if at < best[to as usize] {
                best[to as usize] = at;
                heap.push(Reverse((at, to)));
            }
        };
        for &(to, w) in &tt.transfers[s as usize] {
            relax(to, t + w, &mut heap);
        }
        for &(r, idx) in &tt.stop_routes[s as usize] {
            let route = &tt.routes[r as usize];
            let i = idx as usize;
            if let Some(trip) = route.trips.iter().find(|tr| tr[i].1 >= t) {
                for (&stop, times) in route.stops.iter().zip(trip).skip(i + 1) {
                    relax(stop, times.0, &mut heap);
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::rng::Rng;

    const MIN: Time = 60_000;

    #[test]
    fn service_summarises_a_frequency_line() {
        let mut tt = Timetable::default();
        let stops: Vec<StopId> = (0..3).map(|i| tt.add_stop(&format!("S{i}"), i)).collect();
        // Every 6 min from 06:00 to 10:00, 4 min per hop, 1 min dwell.
        let (fwd, _) = tt.add_frequency_line(
            "L",
            Vehicle::Tram,
            &stops,
            &[4 * MIN, 4 * MIN],
            MIN,
            6 * MIN,
            360 * MIN,
            600 * MIN,
        );
        let s = tt.service(fwd, 420 * MIN, 540 * MIN).unwrap();
        assert_eq!(s.headway_ms, 6 * MIN);
        assert_eq!(s.hop_ms, vec![5 * MIN, 5 * MIN]);
        // Nothing runs before 06:00.
        assert_eq!(tt.service(fwd, 0, 300 * MIN), None);
    }

    /// Every 10 min from 06:00 to 06:20 both ways, 4 min per hop, 1 min dwell.
    fn three_stop_line() -> Timetable {
        let mut tt = Timetable::default();
        let stops: Vec<StopId> = (0..3).map(|i| tt.add_stop(&format!("S{i}"), i)).collect();
        // Leaves every 10 min from 06:00 to 06:20, 4 min per hop, 1 min dwell.
        tt.add_frequency_line(
            "L",
            Vehicle::Tram,
            &stops,
            &[4 * MIN, 4 * MIN],
            MIN,
            10 * MIN,
            360 * MIN,
            380 * MIN,
        );
        tt
    }

    /// Vehicles in service, leaving out those standing at termini.
    fn moving(tt: &Timetable, t: Time, slow: u32) -> Vec<VehicleAt> {
        let mut v = tt.vehicles_slowed(t, slow);
        v.retain(|x| x.bay.is_none());
        v
    }

    #[test]
    fn vehicles_follow_their_schedule() {
        let tt = three_stop_line();
        assert!(moving(&tt, 359 * MIN, 1).is_empty());
        // 06:02: one vehicle each way, halfway along the first hop.
        let v = moving(&tt, 362 * MIN, 1);
        assert_eq!(v.len(), 2);
        for x in &v {
            assert_eq!(x.stop_index, 0);
            assert!((x.fraction - 0.5).abs() < 1e-6);
        }
        // 06:04:30: dwelling at the middle stop.
        let v = moving(&tt, 364 * MIN + 30_000, 1);
        assert!(v.iter().all(|x| x.stop_index == 1 && x.fraction == 0.0));
        // 06:09 (arrives at the end at 06:09): out of service; none yet for 06:10.
        assert!(moving(&tt, 369 * MIN, 1).is_empty());
        // 06:25: the 06:20 trips are under way; the 06:10 ones have finished.
        assert_eq!(moving(&tt, 385 * MIN, 1).len(), 2);

        // Slow motion, twice as slow: every other trip, at half speed. At
        // 06:04 the 06:00 trips are where they really were at 06:02.
        let v = moving(&tt, 364 * MIN, 2);
        assert_eq!(v.len(), 2);
        assert!(v
            .iter()
            .all(|x| x.stop_index == 0 && (x.fraction - 0.5).abs() < 1e-6));
        // The 06:00 trips now finish at 06:18; the 06:10 trips are not shown.
        assert_eq!(moving(&tt, 377 * MIN, 2).len(), 2);
        assert!(moving(&tt, 379 * MIN, 2).is_empty());
        // As many vehicles on the line as really run: two at 06:25.
        assert_eq!(moving(&tt, 385 * MIN, 2).len(), 2);
    }

    #[test]
    fn vehicles_lay_over_at_termini_instead_of_vanishing() {
        let tt = three_stop_line();
        let standing = |t: Time| -> Vec<VehicleAt> {
            tt.vehicles_at(t)
                .into_iter()
                .filter(|v| v.bay.is_some())
                .collect()
        };
        // Trips leave each end at 06:00, 06:10 and 06:20 and take 9 min.
        // 05:57: the first vehicles have pulled out of the depot and wait
        // at both ends.
        assert_eq!(standing(357 * MIN).len(), 2);
        assert!(tt.vehicles_at(354 * MIN).is_empty());
        // The 06:00 trips arrive at 06:09, too late to turn round for the
        // 06:10 departure (3 min break), so that one also comes from the
        // depot; the 06:00 vehicles wait for the 06:20.
        assert_eq!(tt.vehicles_at(367 * MIN).len(), 4);
        let v = standing(375 * MIN);
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|x| x.stop_index == 0 && x.bay == Some(0)));
        // Every vehicle that arrives stands at the terminus: the fleet of
        // four is on show from the second departure until vehicles start
        // pulling in.
        for t in (365 * MIN..384 * MIN).step_by(30_000) {
            assert_eq!(tt.vehicles_at(t).len(), 4, "at {} s", t / 1000);
        }
        // After the last trips they stand 5 min, then pull in.
        assert_eq!(tt.vehicles_at(392 * MIN).len(), 2);
        assert!(tt.vehicles_at(400 * MIN).is_empty());
        // Two at one terminus at once take bays 0 and 1.
        let both = |t| {
            standing(t)
                .iter()
                .filter(|v| v.route == 0)
                .map(|v| v.bay)
                .collect::<Vec<_>>()
        };
        assert_eq!(both(379 * MIN + 30_000), vec![Some(0), Some(1)]);
    }

    /// Two crossing lines plus a transfer walk.
    fn cross_town() -> (Timetable, [StopId; 6]) {
        let mut tt = Timetable::default();
        let a = tt.add_stop("A", 0);
        let b = tt.add_stop("B", 1);
        let c = tt.add_stop("C", 2);
        let d = tt.add_stop("D", 3);
        let e = tt.add_stop("E", 4);
        let f = tt.add_stop("F", 5);
        // Tram A-B-C every 10 min, bus D-B'-E every 15 min, where B' = F is
        // a separate stop a 2-minute walk from B.
        tt.add_frequency_line(
            "Tram 1",
            Vehicle::Tram,
            &[a, b, c],
            &[5 * MIN, 5 * MIN],
            0,
            10 * MIN,
            6 * 60 * MIN,
            22 * 60 * MIN,
        );
        tt.add_frequency_line(
            "Bus 7",
            Vehicle::Bus,
            &[d, f, e],
            &[4 * MIN, 4 * MIN],
            0,
            15 * MIN,
            6 * 60 * MIN,
            22 * 60 * MIN,
        );
        tt.add_transfer(b, f, 2 * MIN);
        (tt, [a, b, c, d, e, f])
    }

    #[test]
    fn direct_ride() {
        let (tt, [a, _, c, ..]) = cross_town();
        let mut r = Raptor::new(&tt, 4);
        r.run(&[(a, 8 * 60 * MIN + MIN)]); // 08:01, next tram 08:10
        assert_eq!(r.arrival(c), Some(8 * 60 * MIN + 20 * MIN));
        assert_eq!(r.journey(c).unwrap().rides(), 1);
    }

    #[test]
    fn transfer_with_walk() {
        let (tt, [a, _, _, _, e, _]) = cross_town();
        let mut r = Raptor::new(&tt, 4);
        r.run(&[(a, 8 * 60 * MIN)]);
        // Tram 08:00 -> B 08:05, walk to F 08:07, bus from D at 08:00
        // passes F 08:04 (missed); next leaves D 08:15, F 08:19, E 08:23.
        let j = r.journey(e).unwrap();
        assert_eq!(j.arrive, 8 * 60 * MIN + 23 * MIN);
        assert_eq!(j.rides(), 2);
        assert!(matches!(j.legs[1], Leg::Walk { .. }));
    }

    #[test]
    fn one_ride_limit_blocks_transfer() {
        let (tt, [a, _, _, _, e, _]) = cross_town();
        let mut r = Raptor::new(&tt, 1);
        r.run(&[(a, 8 * 60 * MIN)]);
        assert_eq!(r.arrival(e), None);
    }

    fn random_timetable(seed: u64) -> Timetable {
        let mut rng = Rng::new(seed);
        let mut tt = Timetable::default();
        let n_stops = 30;
        for s in 0..n_stops {
            tt.add_stop(&format!("S{s}"), s);
        }
        for l in 0..8 {
            let len = 3 + rng.below(6) as usize;
            let mut stops: Vec<StopId> = Vec::new();
            while stops.len() < len {
                let s = rng.below(n_stops as u64) as StopId;
                if !stops.contains(&s) {
                    stops.push(s);
                }
            }
            let runs: Vec<Time> = (1..len).map(|_| (1 + rng.below(8)) * MIN).collect();
            let headway = (5 + rng.below(20)) * MIN;
            let first = rng.below(60) * MIN;
            tt.add_frequency_line(
                &format!("L{l}"),
                Vehicle::Bus,
                &stops,
                &runs,
                30_000,
                headway,
                first,
                first + 6 * 60 * MIN,
            );
        }
        for _ in 0..10 {
            let a = rng.below(n_stops as u64) as StopId;
            let b = rng.below(n_stops as u64) as StopId;
            if a != b {
                tt.add_transfer(a, b, (1 + rng.below(5)) * MIN);
            }
        }
        tt
    }

    #[test]
    fn matches_reference_on_random_timetables() {
        for seed in 0..30 {
            let tt = random_timetable(seed);
            let mut r = Raptor::new(&tt, 12);
            let mut rng = Rng::new(seed + 1000);
            for _ in 0..10 {
                let s = rng.below(tt.stops.len() as u64) as StopId;
                let t0 = rng.below(5 * 60) * MIN;
                r.run(&[(s, t0)]);
                let truth = earliest_arrival_reference(&tt, &[(s, t0)]);
                for stop in 0..tt.stops.len() as StopId {
                    let got = r.arrival(stop).unwrap_or(NEVER);
                    assert_eq!(got, truth[stop as usize], "seed {seed} {s}->{stop}");
                    if let Some(j) = r.journey(stop) {
                        check_journey(&tt, s, t0, stop, &j);
                    }
                }
            }
        }
    }

    fn check_journey(tt: &Timetable, src: StopId, t0: Time, dst: StopId, j: &Journey) {
        let mut at = src;
        let mut now = t0;
        for leg in &j.legs {
            match *leg {
                Leg::Walk { from, to, duration } => {
                    assert_eq!(from, at);
                    assert!(tt.transfers[from as usize].contains(&(to, duration)));
                    now += duration;
                    at = to;
                }
                Leg::Ride {
                    from,
                    to,
                    depart,
                    arrive,
                    ..
                } => {
                    assert_eq!(from, at);
                    assert!(depart >= now, "boarded a vehicle that already left");
                    assert!(arrive >= depart);
                    now = arrive;
                    at = to;
                }
            }
        }
        assert_eq!(at, dst);
        assert_eq!(now, j.arrive);
    }
}
