//! The simulation facade: owns the whole city state, advances time, and
//! exposes the scenario harness used by tests, the CLI runner and CI.

pub mod scenario;

use lc_agents::{ChoiceParams, Network, Opportunities, Population, StopAccess, Trip};
use lc_land::Land;
use lc_movement::{CarJourney, Links};
use lc_network::ChQuery;
use lc_network::{ContractionHierarchy, Graph, Profile};
use lc_transit::Timetable;

/// Simulated time, in milliseconds since the start of day 0.
pub type SimTime = u64;

pub const MS_PER_SECOND: SimTime = 1_000;
pub const MS_PER_DAY: SimTime = 24 * 60 * 60 * MS_PER_SECOND;

/// Fixed movement tick. All simulation steps advance by exactly this much.
pub const TICK_MS: SimTime = MS_PER_SECOND;

/// The full state of one city. Everything the simulation knows lives here,
/// so a save file is a serialization of this struct.
#[derive(Debug, Default)]
pub struct City {
    pub seed: u64,
    pub now: SimTime,
    pub network: Graph,
    pub timetable: Timetable,
    pub population: Population,
    /// Parcels and buildings.
    pub land: Land,
    pub opportunities: Opportunities,
    pub choice: ChoiceParams,
    /// Trips planned for the current day.
    pub trips: Vec<Trip>,
    /// Driving time per edge (ms) that people expect, learned from
    /// previous days. Starts at free flow.
    pub car_weights: Vec<u32>,
    /// Traffic days experienced so far. Expectations are the running mean
    /// of all days (method of successive averages), which damps the
    /// day-to-day oscillation that full re-optimisation would cause.
    pub days_learned: u32,
    /// Results of the most recent simulated day.
    pub last_day: Option<DayStats>,
    /// Walking and cycling routers do not depend on congestion, so they are
    /// reused across days until the network or timetable changes.
    static_routers: Option<StaticRouters>,
}

struct StaticRouters {
    fingerprint: u64,
    walk: ContractionHierarchy,
    bike: ContractionHierarchy,
    access: StopAccess,
}

impl std::fmt::Debug for StaticRouters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StaticRouters({:x})", self.fingerprint)
    }
}

/// Summary of one simulated day of traffic.
#[derive(Clone, Debug, Default)]
pub struct DayStats {
    pub day: u64,
    pub car_trips: usize,
    /// Mean actual driving time per car trip, minutes.
    pub mean_car_minutes: f64,
    /// Mean free-flow driving time for the same routes, minutes.
    pub mean_free_flow_minutes: f64,
    /// Per-edge mean experienced driving time.
    pub link_mean_ms: Vec<u32>,
    /// Per-edge peak hourly volume.
    pub link_peak_hour_volume: Vec<u32>,
    /// Per-edge daily volume.
    pub link_volume: Vec<u32>,
}

impl DayStats {
    /// Congestion index: actual over free-flow driving time (1.0 = no delay).
    pub fn congestion_index(&self) -> f64 {
        if self.mean_free_flow_minutes > 0.0 {
            self.mean_car_minutes / self.mean_free_flow_minutes
        } else {
            1.0
        }
    }
}

impl City {
    pub fn new(seed: u64, network: Graph) -> City {
        City {
            seed,
            now: 0,
            network,
            timetable: Timetable::default(),
            population: Population::default(),
            land: Land::default(),
            opportunities: Opportunities::default(),
            choice: ChoiceParams::default(),
            trips: Vec::new(),
            car_weights: Vec::new(),
            days_learned: 0,
            last_day: None,
            static_routers: None,
        }
    }

    /// Cheap fingerprint of everything walking, cycling and stop access
    /// depend on. If it changes, those routers are rebuilt.
    fn static_fingerprint(&self) -> u64 {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        };
        mix(self.network.node_count() as u64);
        for e in self.network.edges() {
            mix(e.to as u64);
            mix(((e.walk_ms as u64) << 32) | e.bike_ms as u64);
            mix(e.modes.bits() as u64);
        }
        for stop in &self.timetable.stops {
            mix(stop.node as u64);
        }
        mix(self.choice.max_access_walk_ms);
        h
    }

    fn free_flow_weights(&self) -> Vec<u32> {
        self.network.edges().iter().map(|e| e.car_ms).collect()
    }

    /// Plans today's trips: destinations for flexible activities and a
    /// mode for every tour, using driving times learned so far. Routers are
    /// rebuilt so network, timetable and policy changes take effect.
    pub fn plan_trips(&mut self) {
        self.plan_and_route();
    }

    /// Plans trips and returns each car trip's route as edge indices,
    /// paired with the trip's index in `self.trips`.
    pub fn plan_and_route(&mut self) -> Vec<(usize, CarJourney)> {
        if self.car_weights.len() != self.network.edge_count() {
            self.car_weights = self.free_flow_weights();
            self.days_learned = 0;
        }
        let fingerprint = self.static_fingerprint();
        let stale = self
            .static_routers
            .as_ref()
            .is_none_or(|r| r.fingerprint != fingerprint);
        let (car, fresh) = rayon::join(
            || {
                ContractionHierarchy::build_with_weights(
                    &self.network,
                    Profile::Car,
                    &self.car_weights,
                )
            },
            || {
                stale.then(|| {
                    let ((walk, bike), access) = rayon::join(
                        || {
                            rayon::join(
                                || ContractionHierarchy::build(&self.network, Profile::Walk),
                                || ContractionHierarchy::build(&self.network, Profile::Bike),
                            )
                        },
                        || {
                            StopAccess::build(
                                &self.network,
                                &self.timetable,
                                self.choice.max_access_walk_ms,
                            )
                        },
                    );
                    StaticRouters {
                        fingerprint,
                        walk,
                        bike,
                        access,
                    }
                })
            },
        );
        if let Some(r) = fresh {
            self.static_routers = Some(r);
        }
        let statics = self.static_routers.take().expect("static routers built");
        let net = Network {
            walk: &statics.walk,
            bike: &statics.bike,
            car: &car,
            timetable: &self.timetable,
            access: &statics.access,
        };
        let day_seed = self.seed ^ self.day().wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.trips = lc_agents::plan_trips(
            &mut self.population,
            &self.opportunities,
            &net,
            &self.choice,
            day_seed,
        );
        let mut q = ChQuery::new(&car);
        let mut journeys = Vec::new();
        for (i, t) in self.trips.iter().enumerate() {
            if t.mode != lc_agents::TravelMode::Car || t.from == t.to {
                continue;
            }
            let Some(route) = q.route(t.from, t.to) else {
                continue;
            };
            let links = route
                .nodes
                .windows(2)
                .map(|w| {
                    self.network
                        .find_edge(w[0], w[1], Profile::Car, Some(&self.car_weights))
                        .expect("route edge exists") as u32
                })
                .collect();
            journeys.push((
                i,
                CarJourney {
                    depart: t.depart,
                    links,
                },
            ));
        }
        drop(q);
        self.static_routers = Some(statics);
        journeys
    }

    /// Simulates one full day: plan trips with yesterday's expectations,
    /// drive every car trip through the queue model, then learn from the
    /// experienced travel times. Over several days the city settles into a
    /// realistic equilibrium (and reacts to new roads, lines and policies).
    pub fn run_traffic_day(&mut self) -> &DayStats {
        let journeys = self.plan_and_route();
        self.drive_and_learn(&journeys)
    }

    /// Drives the given car journeys through the queue model, learns from
    /// the result and advances to the next day.
    pub fn drive_and_learn(&mut self, journeys: &[(usize, CarJourney)]) -> &DayStats {
        let links = Links::from_graph(&self.network);
        let list: Vec<CarJourney> = journeys.iter().map(|j| j.1.clone()).collect();
        let result = lc_movement::simulate_day(&links, &list);

        let n = list.len().max(1) as f64;
        let actual: f64 = result.travel_ms.iter().map(|&t| t as f64).sum::<f64>() / n / 60_000.0;
        let free: f64 = list
            .iter()
            .map(|j| {
                j.links
                    .iter()
                    .map(|&l| links.free_ms[l as usize] as f64)
                    .sum::<f64>()
            })
            .sum::<f64>()
            / n
            / 60_000.0;

        // Learn: blend experienced link times into expectations.
        self.days_learned += 1;
        // Day 1 replaces the free-flow guess entirely; later days average in.
        let a = 1.0 / self.days_learned as f64;
        for (w, &seen) in self.car_weights.iter_mut().zip(&result.link_mean_ms) {
            *w = ((1.0 - a) * *w as f64 + a * seen as f64).round() as u32;
        }

        self.last_day = Some(DayStats {
            day: self.day(),
            car_trips: list.len(),
            mean_car_minutes: actual,
            mean_free_flow_minutes: free,
            link_mean_ms: result.link_mean_ms,
            link_peak_hour_volume: result.link_peak_hour_volume,
            link_volume: result.link_volume,
        });
        self.now = (self.day() + 1) * MS_PER_DAY;
        self.population.plan_day(&mut lc_network::rng::Rng::new(
            self.seed ^ (self.day() + 1).wrapping_mul(0xD1B5_4A32_D192_ED03),
        ));
        self.last_day.as_ref().expect("just set")
    }

    /// Advances the simulation by one fixed tick.
    pub fn step(&mut self) {
        self.now += TICK_MS;
    }

    /// Runs whole simulated days.
    pub fn run_days(&mut self, days: u32) {
        let end = self.now + days as SimTime * MS_PER_DAY;
        while self.now < end {
            self.step();
        }
    }

    pub fn day(&self) -> u64 {
        self.now / MS_PER_DAY
    }
}
