//! Destination and mode choice by generalized cost.
//!
//! Every option is priced in *equivalent in-vehicle minutes*:
//!
//! ```text
//! C = t_ride + w_walk * t_walk + w_wait * t_wait + transfer_penalty * n_transfers
//!     + mode_constant + money / value_of_time
//! ```
//!
//! Mode is chosen per **tour** (home -> ... -> home), as in tour-based
//! travel models: someone who drives to work drives home. Choices are drawn
//! from a multinomial logit, `P(m) = exp(-theta * C_m) / sum exp(-theta * C_k)`,
//! so people are realistic rather than perfectly optimal.
//!
//! Flexible activities (shop, eat, leisure, errand) pick a destination among
//! sampled candidates by attractiveness and travel cost.

use crate::plan::{Activity, ActivityKind, Time, MINUTE};
use crate::population::{PersonId, Population, Role};
use lc_network::rng::Rng;
use lc_network::{ChQuery, ContractionHierarchy, Graph, NodeId, Profile};
use lc_transit::{Raptor, StopId, Timetable};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TravelMode {
    Walk,
    Bike,
    Car,
    Transit,
}

impl TravelMode {
    pub const ALL: [TravelMode; 4] = [
        TravelMode::Walk,
        TravelMode::Bike,
        TravelMode::Car,
        TravelMode::Transit,
    ];
}

/// Behavioural parameters. Policies (fares, parking prices, fuel tax) feed
/// in here. Weights are relative to one minute riding in a vehicle.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChoiceParams {
    /// Weight of walking minutes on a walk trip.
    pub walk_trip_weight: f64,
    /// Weight of cycling minutes.
    pub bike_weight: f64,
    /// Weight of walking to, from and between transit stops.
    pub access_walk_weight: f64,
    /// Weight of waiting for transit.
    pub wait_weight: f64,
    /// Minutes-equivalent penalty per transfer.
    pub transfer_penalty: f64,
    /// Fixed minutes-equivalent per trip (comfort, habit, hassle).
    pub constant_walk: f64,
    pub constant_bike: f64,
    pub constant_car: f64,
    pub constant_transit: f64,
    /// Time to park and walk from the car, minutes.
    pub parking_search_min: f64,
    /// Money per transit trip.
    pub transit_fare: f64,
    /// Money per car trip for parking at the destination (not at home).
    pub parking_price: f64,
    /// Money per hour of driving (fuel, wear).
    pub car_cost_per_hour: f64,
    /// Value of time as a share of the hourly wage.
    pub value_of_time_share: f64,
    /// Logit sensitivity to generalized cost, per minute.
    pub mode_theta: f64,
    /// Logit sensitivity for destination choice, per minute.
    pub destination_theta: f64,
    /// Candidate destinations sampled per flexible activity.
    pub destination_candidates: usize,
    /// Longest walk to or from a stop, ms.
    pub max_access_walk_ms: Time,
    /// Most vehicles in one transit journey.
    pub max_rides: usize,
    /// Share of people aged 10+ who own a usable bike, percent.
    pub bike_ownership_pct: u64,
    /// Minutes of driving beyond the road out of town to a job, or from a
    /// home, in another town (see [`Network::away`]).
    pub away_drive_min: f64,
}

impl Default for ChoiceParams {
    fn default() -> Self {
        ChoiceParams {
            walk_trip_weight: 1.5,
            bike_weight: 1.8,
            access_walk_weight: 2.0,
            wait_weight: 2.0,
            transfer_penalty: 5.0,
            constant_walk: 0.0,
            constant_bike: 8.0,
            constant_car: 0.0,
            constant_transit: 3.0,
            parking_search_min: 4.0,
            transit_fare: 2.0,
            parking_price: 1.0,
            car_cost_per_hour: 10.0,
            value_of_time_share: 0.5,
            mode_theta: 0.15,
            destination_theta: 0.12,
            destination_candidates: 8,
            max_access_walk_ms: 12 * MINUTE,
            max_rides: 4,
            bike_ownership_pct: 50,
            away_drive_min: 20.0,
        }
    }
}

/// Where flexible activities can happen, with attractiveness weights
/// (later: floor space of shops, restaurants, parks from buildings).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Opportunities {
    pub shop: Vec<(NodeId, f32)>,
    pub eat: Vec<(NodeId, f32)>,
    pub leisure: Vec<(NodeId, f32)>,
    pub errand: Vec<(NodeId, f32)>,
}

/// Stops within walking distance of each network node.
#[derive(Clone, Debug, Default)]
pub struct StopAccess {
    near: Vec<Vec<(StopId, Time)>>,
}

impl StopAccess {
    /// Bounded walking search from every stop. Assumes walking is
    /// symmetric (every footway can be walked both ways).
    pub fn build(graph: &Graph, tt: &Timetable, max_walk_ms: Time) -> StopAccess {
        let n = graph.node_count();
        let mut near = vec![Vec::new(); n];
        let mut dist = vec![Time::MAX; n];
        let mut touched = Vec::new();
        for (stop_id, stop) in tt.stops.iter().enumerate() {
            for &t in &touched {
                dist[t as usize] = Time::MAX;
            }
            touched.clear();
            let mut heap = BinaryHeap::new();
            dist[stop.node as usize] = 0;
            touched.push(stop.node);
            heap.push(Reverse((0, stop.node)));
            while let Some(Reverse((d, u))) = heap.pop() {
                if d > dist[u as usize] {
                    continue;
                }
                near[u as usize].push((stop_id as StopId, d));
                for e in graph.out_edges(u) {
                    let Some(w) = e.travel_ms(Profile::Walk) else {
                        continue;
                    };
                    let nd = d + w as Time;
                    if nd <= max_walk_ms && nd < dist[e.to as usize] {
                        if dist[e.to as usize] == Time::MAX {
                            touched.push(e.to);
                        }
                        dist[e.to as usize] = nd;
                        heap.push(Reverse((nd, e.to)));
                    }
                }
            }
        }
        StopAccess { near }
    }

    pub fn stops_near(&self, node: NodeId) -> &[(StopId, Time)] {
        self.near.get(node as usize).map_or(&[], |v| v.as_slice())
    }
}

/// Everything needed to price trips, built once per simulated day.
pub struct Network<'a> {
    pub walk: &'a ContractionHierarchy,
    pub bike: &'a ContractionHierarchy,
    pub car: &'a ContractionHierarchy,
    pub timetable: &'a Timetable,
    pub access: &'a StopAccess,
    /// Where roads leave town (sorted): a trip to or from one of these
    /// carries on to another town, which only a car reaches, after
    /// [`ChoiceParams::away_drive_min`] more minutes of driving.
    pub away: &'a [NodeId],
}

/// Per-thread query state over a [`Network`].
pub struct Pricer<'a> {
    net: &'a Network<'a>,
    walk: ChQuery<'a>,
    bike: ChQuery<'a>,
    car: ChQuery<'a>,
    raptor: Raptor<'a>,
    params: &'a ChoiceParams,
}

/// One priced way of making a trip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Option_ {
    pub mode: TravelMode,
    /// Door-to-door time, ms.
    pub duration_ms: Time,
    /// Generalized cost, equivalent minutes.
    pub cost: f64,
}

impl<'a> Pricer<'a> {
    pub fn new(net: &'a Network<'a>, params: &'a ChoiceParams) -> Pricer<'a> {
        Pricer {
            net,
            walk: ChQuery::new(net.walk),
            bike: ChQuery::new(net.bike),
            car: ChQuery::new(net.car),
            raptor: Raptor::new(net.timetable, params.max_rides),
            params,
        }
    }

    /// Prices one trip by one mode. `None` if the mode cannot make it.
    pub fn price(
        &mut self,
        mode: TravelMode,
        from: NodeId,
        to: NodeId,
        depart: Time,
        value_of_time_per_min: f64,
    ) -> Option<Option_> {
        let p = self.params;
        let min = |ms: Time| ms as f64 / MINUTE as f64;
        let money = |m: f64| m / value_of_time_per_min.max(0.01);
        let away =
            self.net.away.binary_search(&from).is_ok() || self.net.away.binary_search(&to).is_ok();
        if away {
            if mode != TravelMode::Car {
                return None;
            }
            let t = self.car.distance(from, to)? + (p.away_drive_min * MINUTE as f64) as Time;
            let park = p.parking_search_min;
            let cash = p.parking_price + p.car_cost_per_hour * min(t) / 60.0;
            return Some(Option_ {
                mode,
                duration_ms: t + (park * MINUTE as f64) as Time,
                cost: min(t) + p.access_walk_weight * park + p.constant_car + money(cash),
            });
        }
        if from == to {
            return (mode == TravelMode::Walk).then_some(Option_ {
                mode,
                duration_ms: 0,
                cost: 0.0,
            });
        }
        match mode {
            TravelMode::Walk => {
                let t = self.walk.distance(from, to)?;
                Some(Option_ {
                    mode,
                    duration_ms: t,
                    cost: p.walk_trip_weight * min(t) + p.constant_walk,
                })
            }
            TravelMode::Bike => {
                let t = self.bike.distance(from, to)?;
                Some(Option_ {
                    mode,
                    duration_ms: t,
                    cost: p.bike_weight * min(t) + p.constant_bike,
                })
            }
            TravelMode::Car => {
                let t = self.car.distance(from, to)?;
                let park = p.parking_search_min;
                let duration_ms = t + (park * MINUTE as f64) as Time;
                let cash = p.parking_price + p.car_cost_per_hour * min(t) / 60.0;
                Some(Option_ {
                    mode,
                    duration_ms,
                    cost: min(t) + p.access_walk_weight * park + p.constant_car + money(cash),
                })
            }
            TravelMode::Transit => self.price_transit(from, to, depart, value_of_time_per_min),
        }
    }

    fn price_transit(
        &mut self,
        from: NodeId,
        to: NodeId,
        depart: Time,
        value_of_time_per_min: f64,
    ) -> Option<Option_> {
        let p = self.params;
        let access = self.net.access.stops_near(from);
        let egress = self.net.access.stops_near(to);
        if access.is_empty() || egress.is_empty() {
            return None;
        }
        let sources: Vec<(StopId, Time)> = access.iter().map(|&(s, w)| (s, depart + w)).collect();
        self.raptor.run(&sources);
        let (stop, arrive_door) = egress
            .iter()
            .filter_map(|&(s, w)| self.raptor.arrival(s).map(|a| (s, a + w)))
            .min_by_key(|&(_, t)| t)?;
        let journey = self.raptor.journey(stop)?;
        if journey.rides() == 0 {
            return None; // That is just a walk.
        }
        let mut ride_ms = 0;
        let mut walk_ms = arrive_door - journey.arrive; // egress
        for leg in &journey.legs {
            match *leg {
                lc_transit::Leg::Ride { depart, arrive, .. } => ride_ms += arrive - depart,
                lc_transit::Leg::Walk { duration, .. } => walk_ms += duration,
            }
        }
        // Access walk: from the stop the journey started at.
        let first = match journey.legs.first() {
            Some(lc_transit::Leg::Ride { from, .. }) | Some(lc_transit::Leg::Walk { from, .. }) => {
                *from
            }
            None => return None,
        };
        let access_ms = access.iter().find(|a| a.0 == first).map_or(0, |a| a.1);
        walk_ms += access_ms;
        let duration_ms = arrive_door - depart;
        let wait_ms = duration_ms.saturating_sub(ride_ms + walk_ms);
        let min = |ms: Time| ms as f64 / MINUTE as f64;
        let cost = min(ride_ms)
            + p.access_walk_weight * min(walk_ms)
            + p.wait_weight * min(wait_ms)
            + p.transfer_penalty * (journey.rides() - 1) as f64
            + p.constant_transit
            + p.transit_fare / value_of_time_per_min.max(0.01);
        Some(Option_ {
            mode: TravelMode::Transit,
            duration_ms,
            cost,
        })
    }

    /// Cheapest cost by walk, bike or car (if available). Used to compare
    /// candidate destinations without running transit searches.
    fn quick_cost(
        &mut self,
        from: NodeId,
        to: NodeId,
        car: bool,
        bike: bool,
        vot: f64,
    ) -> Option<f64> {
        let mut best: Option<f64> = None;
        for mode in [TravelMode::Walk, TravelMode::Bike, TravelMode::Car] {
            if (mode == TravelMode::Car && !car) || (mode == TravelMode::Bike && !bike) {
                continue;
            }
            if let Some(o) = self.price(mode, from, to, 0, vot) {
                best = Some(best.map_or(o.cost, |b: f64| b.min(o.cost)));
            }
        }
        best
    }
}

/// A trip someone intends to make today.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Trip {
    pub person: PersonId,
    pub from: NodeId,
    pub to: NodeId,
    pub depart: Time,
    pub mode: TravelMode,
    /// Expected door-to-door time at free flow, ms.
    pub expected_ms: Time,
    /// Purpose: the activity at the destination.
    pub purpose: ActivityKind,
}

fn logit_pick(rng: &mut Rng, costs: &[f64], theta: f64) -> usize {
    let lo = costs.iter().copied().fold(f64::INFINITY, f64::min);
    let weights: Vec<f64> = costs.iter().map(|c| (-theta * (c - lo)).exp()).collect();
    let total: f64 = weights.iter().sum();
    let mut x = rng.unit_f64() * total;
    for (i, w) in weights.iter().enumerate() {
        if x < *w {
            return i;
        }
        x -= w;
    }
    weights.len() - 1
}

/// Weighted sampler with a prefix-sum table: O(log n) per draw.
struct Sampler<'a> {
    items: &'a [(NodeId, f32)],
    cumulative: Vec<f64>,
}

impl<'a> Sampler<'a> {
    fn new(items: &'a [(NodeId, f32)]) -> Sampler<'a> {
        let mut total = 0.0;
        let cumulative = items
            .iter()
            .map(|i| {
                total += i.1.max(0.0) as f64;
                total
            })
            .collect();
        Sampler { items, cumulative }
    }

    fn sample(&self, rng: &mut Rng) -> Option<(NodeId, f32)> {
        let total = *self.cumulative.last()?;
        if total <= 0.0 {
            return None;
        }
        let x = rng.unit_f64() * total;
        let i = self.cumulative.partition_point(|&c| c <= x);
        self.items.get(i.min(self.items.len() - 1)).copied()
    }
}

/// Picks destinations for every flexible activity, then a main mode for
/// each tour, and returns all of today's trips in person order.
/// Picks destinations for every flexible activity, then a main mode for
/// each tour, and returns all of today's trips in person order.
///
/// People are planned in parallel. Each person draws from their own RNG
/// stream derived from `seed` and their id, so results do not depend on the
/// number of threads.
pub fn plan_trips(
    pop: &mut Population,
    opportunities: &Opportunities,
    net: &Network,
    params: &ChoiceParams,
    seed: u64,
) -> Vec<Trip> {
    use rayon::prelude::*;
    let samplers = [
        (ActivityKind::Shop, Sampler::new(&opportunities.shop)),
        (ActivityKind::Eat, Sampler::new(&opportunities.eat)),
        (ActivityKind::Leisure, Sampler::new(&opportunities.leisure)),
        (ActivityKind::Errand, Sampler::new(&opportunities.errand)),
    ];
    let population: &Population = pop;
    let results: Vec<(crate::plan::DayPlan, Vec<Trip>)> = (0..population.person_count())
        .into_par_iter()
        .map_init(
            || Pricer::new(net, params),
            |pricer, person| {
                let mut rng = Rng::new(seed ^ (person as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                plan_person(population, person, pricer, &samplers, params, &mut rng)
            },
        )
        .collect();
    let mut trips = Vec::new();
    for (person, (plan, mut t)) in results.into_iter().enumerate() {
        pop.p_plan[person] = plan;
        trips.append(&mut t);
    }
    trips
}

fn plan_person(
    pop: &Population,
    person: usize,
    pricer: &mut Pricer,
    samplers: &[(ActivityKind, Sampler); 4],
    params: &ChoiceParams,
    rng: &mut Rng,
) -> (crate::plan::DayPlan, Vec<Trip>) {
    let mut trips = Vec::new();
    let hh = pop.p_household[person] as usize;
    let has_car = pop.hh_cars[hh] > 0 && pop.p_age[person] >= 18;
    // Bike ownership is a stable trait of the person, not redrawn daily.
    let owns_bike = Rng::new(0xB1CE_0000 ^ person as u64).below(100) < params.bike_ownership_pct;
    let can_bike = owns_bike && pop.p_age[person] >= 10 && pop.p_role[person] != Role::Child;
    // Hourly wage approximated as income / 2000 hours, per person.
    let vot = params.value_of_time_share * pop.hh_income[hh] as f64 / 2000.0 / 60.0;
    let vot = vot.max(0.05);

    // Destination choice for flexible activities.
    let mut plan = pop.p_plan[person].clone();
    for i in 1..plan.activities.len() {
        if plan.activities[i].location.is_some() {
            continue;
        }
        let prev = plan.activities[i - 1]
            .location
            .expect("previous activity has a location");
        let kind = plan.activities[i].kind;
        let sampler = &samplers
            .iter()
            .find(|s| s.0 == kind)
            .unwrap_or(&samplers[3])
            .1;
        let mut candidates = Vec::new();
        for _ in 0..params.destination_candidates {
            if let Some((node, attr)) = sampler.sample(rng) {
                if let Some(c) = pricer.quick_cost(prev, node, has_car, can_bike, vot) {
                    candidates.push((
                        node,
                        c - (attr.max(1e-6) as f64).ln() / params.destination_theta,
                    ));
                }
            }
        }
        let chosen = if candidates.is_empty() {
            prev // Nothing reachable: do it nearby (e.g. at home).
        } else {
            let costs: Vec<f64> = candidates.iter().map(|c| c.1).collect();
            candidates[logit_pick(rng, &costs, params.destination_theta)].0
        };
        plan.activities[i].location = Some(chosen);
    }

    // Split into tours at home and choose one mode per tour.
    let acts: &[Activity] = &plan.activities;
    let home = acts[0].location.expect("home");
    let mut start = 0;
    while start + 1 < acts.len() {
        let mut end = start + 1;
        while acts[end].location != Some(home) || acts[end].kind != ActivityKind::Home {
            end += 1;
        }
        let legs: Vec<(NodeId, NodeId, Time, ActivityKind)> = (start..end)
            .map(|i| {
                let a = &acts[i];
                (
                    a.location.unwrap(),
                    acts[i + 1].location.unwrap(),
                    a.start + a.duration.unwrap_or(0),
                    acts[i + 1].kind,
                )
            })
            .collect();
        let mut modes = Vec::new();
        let mut costs = Vec::new();
        let mut durations = Vec::new();
        for mode in TravelMode::ALL {
            if (mode == TravelMode::Car && !has_car) || (mode == TravelMode::Bike && !can_bike) {
                continue;
            }
            let mut total = 0.0;
            let mut ds = Vec::with_capacity(legs.len());
            let mut ok = true;
            for &(from, to, depart, _) in &legs {
                match pricer.price(mode, from, to, depart, vot) {
                    Some(o) => {
                        total += o.cost;
                        ds.push(o.duration_ms);
                    }
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                modes.push(mode);
                costs.push(total);
                durations.push(ds);
            }
        }
        if !modes.is_empty() {
            let k = logit_pick(rng, &costs, params.mode_theta);
            for (leg, &d) in legs.iter().zip(&durations[k]) {
                trips.push(Trip {
                    person: person as PersonId,
                    from: leg.0,
                    to: leg.1,
                    depart: leg.2,
                    mode: modes[k],
                    expected_ms: d,
                    purpose: leg.3,
                });
            }
        }
        start = end;
    }
    (plan, trips)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::{EdgeSpec, Modes};
    use lc_transit::Vehicle;

    /// A 4 km straight avenue with a footpath shortcut and a tram.
    fn corridor() -> (Graph, Timetable) {
        let all = Modes::WALK | Modes::BIKE | Modes::CAR;
        let mut specs = Vec::new();
        for i in 0..40u32 {
            for (a, b) in [(i, i + 1), (i + 1, i)] {
                specs.push(EdgeSpec {
                    from: a,
                    to: b,
                    length_m: 100.0,
                    speed_mps: 13.9,
                    modes: all,
                });
            }
        }
        let g = Graph::from_edges(41, &specs);
        let mut tt = Timetable::default();
        let stops: Vec<StopId> = (0..=40)
            .step_by(5)
            .map(|n| tt.add_stop(&format!("T{n}"), n))
            .collect();
        let runs = vec![MINUTE; stops.len() - 1];
        tt.add_frequency_line(
            "Tram",
            Vehicle::Tram,
            &stops,
            &runs,
            20_000,
            5 * MINUTE,
            0,
            24 * 60 * MINUTE,
        );
        (g, tt)
    }

    #[test]
    fn prices_every_mode_sensibly() {
        let (g, tt) = corridor();
        let walk = ContractionHierarchy::build(&g, Profile::Walk);
        let bike = ContractionHierarchy::build(&g, Profile::Bike);
        let car = ContractionHierarchy::build(&g, Profile::Car);
        let params = ChoiceParams::default();
        let access = StopAccess::build(&g, &tt, params.max_access_walk_ms);
        let net = Network {
            walk: &walk,
            bike: &bike,
            car: &car,
            timetable: &tt,
            access: &access,
            away: &[],
        };
        let mut pricer = Pricer::new(&net, &params);
        let vot = 0.5;
        let short: Vec<_> = TravelMode::ALL
            .iter()
            .filter_map(|&m| pricer.price(m, 10, 12, 8 * 60 * MINUTE, vot))
            .collect();
        let long: Vec<_> = TravelMode::ALL
            .iter()
            .filter_map(|&m| pricer.price(m, 0, 40, 8 * 60 * MINUTE, vot))
            .collect();
        let best = |v: &[Option_]| {
            v.iter()
                .min_by(|a, b| a.cost.total_cmp(&b.cost))
                .unwrap()
                .mode
        };
        assert_eq!(best(&short), TravelMode::Walk, "{short:?}");
        assert_ne!(best(&long), TravelMode::Walk, "{long:?}");
        let transit = long.iter().find(|o| o.mode == TravelMode::Transit).unwrap();
        // 8 one-minute hops + 7 dwells of 20 s + waiting + 0 m access.
        assert!(transit.duration_ms < 20 * MINUTE, "{transit:?}");
    }

    #[test]
    fn higher_fare_lowers_transit_choice() {
        let (g, tt) = corridor();
        let walk = ContractionHierarchy::build(&g, Profile::Walk);
        let bike = ContractionHierarchy::build(&g, Profile::Bike);
        let car = ContractionHierarchy::build(&g, Profile::Car);
        let cheap = ChoiceParams::default();
        let dear = ChoiceParams {
            transit_fare: 15.0,
            ..ChoiceParams::default()
        };
        let access = StopAccess::build(&g, &tt, cheap.max_access_walk_ms);
        let net = Network {
            walk: &walk,
            bike: &bike,
            car: &car,
            timetable: &tt,
            access: &access,
            away: &[],
        };
        let a = Pricer::new(&net, &cheap)
            .price(TravelMode::Transit, 0, 40, 0, 0.3)
            .unwrap();
        let b = Pricer::new(&net, &dear)
            .price(TravelMode::Transit, 0, 40, 0, 0.3)
            .unwrap();
        assert!(b.cost > a.cost + 30.0);
    }

    #[test]
    fn only_a_car_reaches_another_town() {
        let (g, tt) = corridor();
        let walk = ContractionHierarchy::build(&g, Profile::Walk);
        let bike = ContractionHierarchy::build(&g, Profile::Bike);
        let car = ContractionHierarchy::build(&g, Profile::Car);
        let params = ChoiceParams::default();
        let access = StopAccess::build(&g, &tt, params.max_access_walk_ms);
        let mut net = Network {
            walk: &walk,
            bike: &bike,
            car: &car,
            timetable: &tt,
            access: &access,
            away: &[],
        };
        let in_town = Pricer::new(&net, &params)
            .price(TravelMode::Car, 10, 40, 0, 0.5)
            .unwrap();
        net.away = &[40];
        let mut pricer = Pricer::new(&net, &params);
        for m in [TravelMode::Walk, TravelMode::Bike, TravelMode::Transit] {
            assert!(pricer.price(m, 10, 40, 0, 0.5).is_none(), "{m:?}");
            assert!(pricer.price(m, 40, 10, 0, 0.5).is_none(), "{m:?}");
        }
        // The drive goes on past the edge of town for `away_drive_min`.
        let out = pricer.price(TravelMode::Car, 10, 40, 0, 0.5).unwrap();
        let back = pricer.price(TravelMode::Car, 40, 10, 0, 0.5).unwrap();
        let extra = (params.away_drive_min * MINUTE as f64) as Time;
        assert_eq!(out.duration_ms, in_town.duration_ms + extra);
        assert_eq!(back.duration_ms, out.duration_ms);
        assert!(out.cost > in_town.cost + params.away_drive_min);
    }
}
