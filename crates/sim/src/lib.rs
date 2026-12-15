//! The simulation facade: owns the whole city state, advances time, and
//! exposes the scenario harness used by tests, the CLI runner and CI.

pub mod scenario;

use lc_agents::{ChoiceParams, Network, Opportunities, Population, StopAccess, Trip};
use lc_land::{AccessParams, BuildRules, Land, Location, Market, RoundReport, Use};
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
    /// What developers may build (policy).
    pub build_rules: BuildRules,
    /// Construction costs and investor expectations.
    pub market: Market,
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
            build_rules: BuildRules::default(),
            market: Market::default(),
            opportunities: Opportunities::default(),
            choice: ChoiceParams::default(),
            trips: Vec::new(),
            car_weights: Vec::new(),
            days_learned: 0,
            last_day: None,
            static_routers: None,
        }
    }

    /// Location quality of every node, normalised to 0..1, from where
    /// people live and work and where shops are.
    pub fn location(&self) -> Location {
        let n = self.network.node_count();
        let pop = &self.population;
        let mut people = vec![0f32; n];
        for &h in &pop.p_household {
            people[pop.hh_home[h as usize] as usize] += 1.0;
        }
        let mut jobs = vec![0f32; n];
        for w in pop.p_work.iter().flatten() {
            jobs[*w as usize] += 1.0;
        }
        let land_jobs: Vec<f32> = [Use::Retail, Use::Office, Use::Workshop]
            .iter()
            .map(|&u| self.land.units_by_node(u, n))
            .fold(vec![0f32; n], |acc, v| {
                acc.iter().zip(v).map(|(a, b)| a + b).collect()
            });
        for (j, l) in jobs.iter_mut().zip(land_jobs) {
            *j = j.max(l);
        }
        let retail = self.land.floor_by_node(Use::Retail, n);
        let norm = |v: Vec<f32>| {
            let max = v.iter().copied().fold(0.0f32, f32::max).max(1e-6);
            v.into_iter().map(|x| x / max).collect::<Vec<f32>>()
        };
        let (walk_jobs, (car_jobs, (walk_people, walk_retail))) = rayon::join(
            || lc_land::accessibility(&self.network, &jobs, AccessParams::walk()),
            || {
                rayon::join(
                    || lc_land::accessibility(&self.network, &jobs, AccessParams::car()),
                    || {
                        rayon::join(
                            || lc_land::accessibility(&self.network, &people, AccessParams::walk()),
                            || lc_land::accessibility(&self.network, &retail, AccessParams::walk()),
                        )
                    },
                )
            },
        );
        // A town with no shops yet: every place is equally (un)served.
        let walk_retail = if retail.iter().all(|&r| r == 0.0) {
            vec![0.0; n]
        } else {
            norm(walk_retail)
        };
        Location {
            walk_jobs: norm(walk_jobs),
            car_jobs: norm(car_jobs),
            walk_people: norm(walk_people),
            walk_retail,
        }
    }

    /// Floor space the current population needs, per use: a home per
    /// household plus 5% vacancy, and workplaces for every worker (20%
    /// retail, 50% office, 30% workshop) plus shops for residents.
    pub fn floor_demand(&self) -> [f32; 5] {
        let pop = &self.population;
        let households = pop.household_count() as f32;
        let workers = pop.p_work.iter().filter(|w| w.is_some()).count() as f32;
        let residents = pop.person_count() as f32;
        [
            households * 1.05 * Use::Housing.m2_per_unit(),
            (workers * 0.2 * Use::Retail.m2_per_unit()).max(residents * 1.5),
            workers * 0.5 * Use::Office.m2_per_unit(),
            workers * 0.3 * Use::Workshop.m2_per_unit(),
            0.0,
        ]
    }

    /// One development round: developers consider `share` of all parcels
    /// and build where the location, demand and rules make it pay.
    pub fn develop(&mut self, share: f64) -> RoundReport {
        let loc = self.location();
        self.market.demand_m2 = self.floor_demand();
        let seed = self.seed ^ 0xDE5E_1095 ^ self.day().wrapping_mul(0x2545_F491_4F6C_DD1D);
        let day = self.day() as u32;
        let report = lc_land::develop(
            &mut self.land,
            &loc,
            &self.build_rules,
            &self.market,
            share,
            day,
            seed,
        );
        self.now += MS_PER_DAY;
        report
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
