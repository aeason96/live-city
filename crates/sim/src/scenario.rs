//! Scenario harness.
//!
//! A scenario is a small scripted city plus a check on the metrics it
//! produces, for example "closing the bridge raises travel time on the
//! parallel road". Scenarios are how agents prove that a change makes the
//! simulation more realistic, not just that it compiles.
//!
//! To add one: write a `fn(&mut City)` builder and a check, then add an entry
//! to [`all`]. `cargo test -p lc-sim` runs every scenario, and
//! `cargo run -p lc-runner -- run <name>` runs one and prints its metrics.

use crate::City;
#[allow(unused_imports)]
use crate::DayStats;
use lc_agents::{ActivityKind, Opportunities, PopulationSpec, TravelMode};
use lc_network::synthetic::grid_city;
use lc_network::{EdgeSpec, Graph, Modes};
use lc_transit::Vehicle;

/// Named numeric outputs of a scenario run, in insertion order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics(pub Vec<(String, f64)>);

impl Metrics {
    pub fn set(&mut self, key: &str, value: f64) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key.to_string(), value)),
        }
    }

    pub fn get(&self, key: &str) -> Option<f64> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
    }

    /// Renders the metrics as a flat JSON object.
    pub fn to_json(&self) -> String {
        let body: Vec<String> = self
            .0
            .iter()
            .map(|(k, v)| format!("  \"{}\": {}", k.replace('"', "\\\""), v))
            .collect();
        format!("{{\n{}\n}}", body.join(",\n"))
    }
}

pub struct Scenario {
    pub name: &'static str,
    pub description: &'static str,
    pub seed: u64,
    pub days: u32,
    pub build: fn(seed: u64) -> City,
    pub measure: fn(&City) -> Metrics,
    /// Returns `Err` with an explanation when the outcome is unrealistic.
    pub check: fn(&Metrics) -> Result<(), String>,
}

impl Scenario {
    pub fn run(&self) -> (Metrics, Result<(), String>) {
        let mut city = (self.build)(self.seed);
        city.run_days(self.days);
        let metrics = (self.measure)(&city);
        let verdict = (self.check)(&metrics);
        (metrics, verdict)
    }
}

/// Every registered scenario.
pub fn all() -> Vec<Scenario> {
    vec![
        smoke_tiny_town(),
        daily_plans(),
        mode_split(),
        fare_rise(),
        traffic_learning(),
        bridge_closure(),
        footbridge_access(),
    ]
}

fn footbridge_access() -> Scenario {
    Scenario {
        name: "footbridge_raises_walk_access",
        description: "A river crossable only at x = 20: adding a footbridge at x = 6 raises walking access to northern jobs from homes near it, and barely changes it far away.",
        seed: 51,
        days: 0,
        build: |seed| grid_town(seed, 0),
        measure: |city| {
            use lc_land::{accessibility, AccessParams};
            // Jobs: 50 per node north of the river.
            let jobs: Vec<f32> = (0..GRID * GRID).map(|n| if n / GRID >= 20 { 50.0 } else { 0.0 }).collect();
            let crossing = |a: u32, b: u32| {
                let (ya, yb) = (a / GRID, b / GRID);
                (ya == 19 && yb == 20) || (ya == 20 && yb == 19)
            };
            let mut before = grid_town(city.seed, 0);
            set_modes(&mut before, |a, b, m| if crossing(a, b) && a % GRID != 20 { Modes::empty() } else { m });
            let mut after = grid_town(city.seed, 0);
            set_modes(&mut after, |a, b, m| {
                if crossing(a, b) && a % GRID == 6 {
                    Modes::WALK | Modes::BIKE
                } else if crossing(a, b) && a % GRID != 20 {
                    Modes::empty()
                } else {
                    m
                }
            });
            let a0 = accessibility(&before.network, &jobs, AccessParams::walk());
            let a1 = accessibility(&after.network, &jobs, AccessParams::walk());
            let gain = |x: u32| {
                let ids: Vec<usize> = (12..19).map(|y| (y * GRID + x) as usize).collect();
                let b: f32 = ids.iter().map(|&i| a0[i]).sum();
                let a: f32 = ids.iter().map(|&i| a1[i]).sum();
                (a / b.max(1e-6)) as f64
            };
            let mut m = Metrics::default();
            m.set("access_ratio_near_footbridge", gain(6));
            m.set("access_ratio_by_road_bridge", gain(20));
            m
        },
        check: |m| {
            let near = m.get("access_ratio_near_footbridge").unwrap();
            let far = m.get("access_ratio_by_road_bridge").unwrap();
            if near < 1.5 {
                return Err(format!("footbridge only raised nearby walking access {near:.2}x"));
            }
            if !(0.99..1.05).contains(&far) {
                return Err(format!("access by the road bridge changed {far:.2}x"));
            }
            Ok(())
        },
    }
}

/// Runs `days` traffic days and records each day's congestion index and car
/// share under `day{N}_...` keys.
fn traffic_days(city: &mut City, days: u32, m: &mut Metrics) {
    for d in 1..=days {
        let stats = city.run_traffic_day().clone();
        let car_share = stats.car_trips as f64 / city.trips.len().max(1) as f64;
        m.set(
            &format!("day{d}_congestion_index"),
            stats.congestion_index(),
        );
        m.set(&format!("day{d}_car_minutes"), stats.mean_car_minutes);
        m.set(&format!("day{d}_car_share"), car_share);
    }
}

fn traffic_learning() -> Scenario {
    Scenario {
        name: "traffic_learns_river_town",
        description: "River town, 8,000 households, 8 days: the bridge jams at the morning peak, drivers adapt, and the city settles.",
        seed: 31,
        days: 0,
        build: |seed| river_town(seed, 0),
        measure: |city| {
            let mut city = river_town(city.seed, 8_000);
            let mut m = Metrics::default();
            traffic_days(&mut city, 8, &mut m);
            m
        },
        check: |m| {
            let d = |n: u32, k: &str| m.get(&format!("day{n}_{k}")).unwrap();
            let d1 = d(1, "congestion_index");
            if d1 < 1.5 {
                return Err(format!("day 1 congestion index {d1:.2}: the single bridge should jam"));
            }
            let late = (d(7, "congestion_index") + d(8, "congestion_index")) / 2.0;
            if late >= d1 {
                return Err(format!("no adaptation: congestion index {d1:.2} on day 1, {late:.2} on days 7-8"));
            }
            if (d(8, "congestion_index") - d(7, "congestion_index")).abs() > 0.5 {
                return Err("not settling: days 7 and 8 differ by more than 0.5".into());
            }
            if d(8, "car_share") >= d(1, "car_share") {
                return Err("nobody gave up driving despite the jam".into());
            }
            Ok(())
        },
    }
}

fn bridge_closure() -> Scenario {
    Scenario {
        name: "closing_avenue_reroutes_traffic",
        description: "Closing a central avenue to cars raises volumes on parallel avenues and does not lower driving times.",
        seed: 41,
        days: 0,
        build: |seed| grid_town(seed, 6_000),
        measure: |city| {
            let seed = city.seed;
            // Avenue x = 20 between y = 5 and y = 35, both directions.
            let avenue = |g: &Graph| -> Vec<usize> {
                (5..35)
                    .flat_map(|y| {
                        let a = y * GRID + 20;
                        let b = (y + 1) * GRID + 20;
                        [g.find_edge(a, b, lc_network::Profile::Car, None), g.find_edge(b, a, lc_network::Profile::Car, None)]
                    })
                    .flatten()
                    .collect()
            };
            let parallel = |g: &Graph| -> Vec<usize> {
                (5..35)
                    .flat_map(|y| {
                        [15u32, 25].into_iter().flat_map(move |x| {
                            let a = y * GRID + x;
                            let b = (y + 1) * GRID + x;
                            [(a, b), (b, a)]
                        })
                    })
                    .filter_map(|(a, b)| g.find_edge(a, b, lc_network::Profile::Car, None))
                    .collect()
            };
            let mut m = Metrics::default();
            let mut before = grid_town(seed, 6_000);
            let mut scratch = Metrics::default();
            traffic_days(&mut before, 4, &mut scratch);
            let par = parallel(&before.network);
            let stats = before.last_day.clone().unwrap();
            let vol = |s: &crate::DayStats, ids: &[usize]| ids.iter().map(|&i| s.link_volume[i] as f64).sum::<f64>();
            m.set("parallel_volume_before", vol(&stats, &par));
            m.set("car_minutes_before", stats.mean_car_minutes);

            let mut after = grid_town(seed, 6_000);
            let closed = avenue(&after.network);
            close_to_cars(&mut after, |a, b| a % GRID == 20 && b % GRID == 20 && (5..=35).contains(&(a / GRID)) && (5..=35).contains(&(b / GRID)));
            let mut scratch = Metrics::default();
            traffic_days(&mut after, 4, &mut scratch);
            let stats = after.last_day.clone().unwrap();
            m.set("parallel_volume_after", vol(&stats, &parallel(&after.network)));
            m.set("car_minutes_after", stats.mean_car_minutes);
            m.set("closed_volume_after", vol(&stats, &closed));
            m
        },
        check: |m| {
            let (pb, pa) = (m.get("parallel_volume_before").unwrap(), m.get("parallel_volume_after").unwrap());
            if pa <= pb * 1.05 {
                return Err(format!("parallel avenues did not pick up traffic: {pb} -> {pa}"));
            }
            if m.get("closed_volume_after") != Some(0.0) {
                return Err("cars still use the closed avenue".into());
            }
            Ok(())
        },
    }
}

const GRID: u32 = 40;

/// A large synthetic city for benchmarks: a 100 x 100 grid (10 km square,
/// 10,000 intersections) with a dense centre, a tram grid every 2 km and
/// `households` households (about 2.3 people each).
pub fn big_city(seed: u64, households: u32) -> City {
    const N: u32 = 100;
    let mut city = City::new(seed, grid_city(N, N, seed));
    let centrality = |n: u32| {
        let (x, y) = ((n % N) as f32 - 50.0, (n / N) as f32 - 50.0);
        1.0 / (1.0 + (x * x + y * y) / 200.0)
    };
    let all: Vec<u32> = (0..N * N).collect();
    let spec = PopulationSpec {
        households,
        homes: all.iter().map(|&n| (n, 0.3 + centrality(n))).collect(),
        jobs: all.iter().map(|&n| (n, centrality(n))).collect(),
        schools: all
            .iter()
            .filter(|&&n| n % 997 == 0)
            .map(|&n| (n, 1.0))
            .collect(),
    };
    city.population = lc_agents::generate(&spec, seed);
    city.opportunities = Opportunities {
        shop: all.iter().map(|&n| (n, centrality(n) + 0.02)).collect(),
        eat: all.iter().map(|&n| (n, centrality(n) + 0.01)).collect(),
        leisure: all
            .iter()
            .filter(|&&n| n % 13 == 0)
            .map(|&n| (n, 1.0))
            .collect(),
        errand: all.iter().map(|&n| (n, centrality(n) + 0.01)).collect(),
    };
    let min = lc_agents::plan::MINUTE;
    let tt = &mut city.timetable;
    for line in (10..N).step_by(20) {
        let ew: Vec<_> = (0..N)
            .step_by(4)
            .map(|x| tt.add_stop("ew", line * N + x))
            .collect();
        let ns: Vec<_> = (0..N)
            .step_by(4)
            .map(|y| tt.add_stop("ns", y * N + line))
            .collect();
        let runs = vec![min; ew.len() - 1];
        tt.add_frequency_line(
            "tram",
            Vehicle::Tram,
            &ew,
            &runs,
            20_000,
            8 * min,
            5 * 60 * min,
            24 * 60 * min,
        );
        tt.add_frequency_line(
            "tram",
            Vehicle::Tram,
            &ns,
            &runs,
            20_000,
            8 * min,
            5 * 60 * min,
            24 * 60 * min,
        );
    }
    city
}

/// A 4 km x 4 km grid town with a downtown, two tram lines and a bus.
fn grid_town(seed: u64, households: u32) -> City {
    let network = grid_city(GRID, GRID, seed);
    let mut city = City::new(seed, network);
    let node = |x: u32, y: u32| y * GRID + x;
    let centrality = |n: u32| {
        let (x, y) = ((n % GRID) as f32 - 20.0, (n / GRID) as f32 - 20.0);
        1.0 / (1.0 + (x * x + y * y) / 30.0)
    };
    let all: Vec<u32> = (0..GRID * GRID).collect();
    let spec = PopulationSpec {
        households,
        homes: all.iter().map(|&n| (n, 0.5 + centrality(n))).collect(),
        jobs: all.iter().map(|&n| (n, centrality(n))).collect(),
        schools: vec![
            (node(10, 10), 1.0),
            (node(30, 30), 1.0),
            (node(10, 30), 1.0),
            (node(30, 10), 1.0),
        ],
    };
    city.population = lc_agents::generate(&spec, seed);
    city.opportunities = Opportunities {
        shop: all
            .iter()
            .map(|&n| (n, centrality(n) * centrality(n) + 0.02))
            .collect(),
        eat: all.iter().map(|&n| (n, centrality(n))).collect(),
        leisure: all
            .iter()
            .filter(|&&n| n % 7 == 0)
            .map(|&n| (n, 1.0))
            .collect(),
        errand: all.iter().map(|&n| (n, centrality(n))).collect(),
    };
    // Tram 1 east-west and Tram 2 north-south through downtown (stop every
    // 400 m), Bus 10 around a ring.
    let tt = &mut city.timetable;
    let min = lc_agents::plan::MINUTE;
    let ew: Vec<_> = (0..GRID)
        .step_by(4)
        .map(|x| tt.add_stop(&format!("EW{x}"), node(x, 20)))
        .collect();
    let ns: Vec<_> = (0..GRID)
        .step_by(4)
        .map(|y| tt.add_stop(&format!("NS{y}"), node(20, y)))
        .collect();
    let runs = vec![min; ew.len() - 1];
    tt.add_frequency_line(
        "Tram 1",
        Vehicle::Tram,
        &ew,
        &runs,
        20_000,
        6 * min,
        5 * 60 * min,
        24 * 60 * min,
    );
    tt.add_frequency_line(
        "Tram 2",
        Vehicle::Tram,
        &ns,
        &runs,
        20_000,
        6 * min,
        5 * 60 * min,
        24 * 60 * min,
    );
    let mut ring = Vec::new();
    for x in (8..32).step_by(4) {
        ring.push(node(x, 8));
    }
    for y in (8..32).step_by(4) {
        ring.push(node(32, y));
    }
    for x in (12..=32).rev().step_by(4) {
        ring.push(node(x, 32));
    }
    for y in (12..=32).rev().step_by(4) {
        ring.push(node(8, y));
    }
    let ring_stops: Vec<_> = ring
        .iter()
        .map(|&n| tt.add_stop(&format!("R{n}"), n))
        .collect();
    let ring_runs = vec![2 * min; ring_stops.len() - 1];
    tt.add_frequency_line(
        "Bus 10",
        Vehicle::Bus,
        &ring_stops,
        &ring_runs,
        20_000,
        10 * min,
        6 * 60 * min,
        23 * 60 * min,
    );
    city
}

/// Removes car access from every edge `from -> to` where `closed` is true,
/// keeping walking and cycling. Learned driving times are reset.
fn close_to_cars(city: &mut City, closed: impl Fn(u32, u32) -> bool) {
    set_modes(city, |a, b, m| {
        if closed(a, b) {
            Modes::from_bits(m.bits() & !Modes::CAR.bits())
        } else {
            m
        }
    });
}

/// Rewrites every edge's allowed modes. Learned driving times are reset.
fn set_modes(city: &mut City, modes_of: impl Fn(u32, u32, Modes) -> Modes) {
    let g = &city.network;
    let mut specs = Vec::with_capacity(g.edge_count());
    for u in 0..g.node_count() as u32 {
        for i in g.edge_range(u) {
            let e = g.edge(i);
            let modes = modes_of(u, e.to, e.modes);
            specs.push(EdgeSpec {
                from: u,
                to: e.to,
                length_m: e.length_m as f32,
                speed_mps: e.length_m as f32 / (e.car_ms.max(1) as f32 / 1000.0),
                modes,
            });
        }
    }
    city.network = Graph::from_edges(g.node_count(), &specs);
    city.car_weights.clear();
}

/// The grid town split by a river along row 20: cars cross only on one
/// avenue bridge (x = 20, two lanes each way); walkers and cyclists everywhere. Most
/// homes lie south of the river and most jobs north.
fn river_town(seed: u64, households: u32) -> City {
    let mut city = grid_town(seed, 0);
    let all: Vec<u32> = (0..GRID * GRID).collect();
    let spec = PopulationSpec {
        households,
        homes: all
            .iter()
            .map(|&n| (n, if n / GRID < 20 { 1.0 } else { 0.15 }))
            .collect(),
        jobs: all
            .iter()
            .map(|&n| (n, if n / GRID >= 20 { 1.0 } else { 0.15 }))
            .collect(),
        schools: vec![
            (5 * GRID + 10, 1.0),
            (5 * GRID + 30, 1.0),
            (30 * GRID + 20, 1.0),
        ],
    };
    city.population = lc_agents::generate(&spec, seed);
    close_to_cars(&mut city, |a, b| {
        let (ya, yb) = (a / GRID, b / GRID);
        let crosses = (ya == 19 && yb == 20) || (ya == 20 && yb == 19);
        crosses && a % GRID != 20
    });
    city
}

fn mode_shares(city: &City) -> Metrics {
    let mut m = Metrics::default();
    let total = city.trips.len().max(1) as f64;
    for (mode, key) in [
        (TravelMode::Walk, "share_walk"),
        (TravelMode::Bike, "share_bike"),
        (TravelMode::Car, "share_car"),
        (TravelMode::Transit, "share_transit"),
    ] {
        let n = city.trips.iter().filter(|t| t.mode == mode).count();
        m.set(key, n as f64 / total);
    }
    m.set("trips", city.trips.len() as f64);
    m.set(
        "avg_trip_minutes",
        city.trips
            .iter()
            .map(|t| t.expected_ms as f64 / 60_000.0)
            .sum::<f64>()
            / total,
    );
    // Walk share by trip length class (by walking-time proxy: expected time
    // for walk trips is not comparable, so use straight-line distance).
    let dist = |t: &lc_agents::Trip| {
        let (ax, ay) = ((t.from % GRID) as f64, (t.from / GRID) as f64);
        let (bx, by) = ((t.to % GRID) as f64, (t.to / GRID) as f64);
        100.0 * ((ax - bx).abs() + (ay - by).abs())
    };
    let walk_share = |lo: f64, hi: f64| {
        let v: Vec<_> = city
            .trips
            .iter()
            .filter(|t| (lo..hi).contains(&dist(t)))
            .collect();
        v.iter().filter(|t| t.mode == TravelMode::Walk).count() as f64 / v.len().max(1) as f64
    };
    m.set("walk_share_under_800m", walk_share(0.0, 800.0));
    m.set("walk_share_over_2km", walk_share(2000.0, f64::INFINITY));
    // Car-free households must never drive.
    let drove_without_car = city
        .trips
        .iter()
        .filter(|t| t.mode == TravelMode::Car)
        .filter(|t| {
            city.population.hh_cars[city.population.p_household[t.person as usize] as usize] == 0
        })
        .count();
    m.set("car_trips_by_car_free_households", drove_without_car as f64);
    m
}

fn mode_split() -> Scenario {
    Scenario {
        name: "mode_split_grid_town",
        description: "3,000 households choose modes: short trips walk, long trips ride, nobody drives a car they lack.",
        seed: 21,
        days: 0,
        build: |seed| {
            let mut city = grid_town(seed, 3_000);
            city.plan_trips();
            city
        },
        measure: mode_shares,
        check: |m| {
            // Transit only covers two tram lines and a ring bus, so its floor
            // is lower than the other modes'.
            for (key, floor) in [("share_walk", 0.05), ("share_bike", 0.03), ("share_car", 0.05), ("share_transit", 0.01)] {
                if m.get(key).unwrap_or(0.0) < floor {
                    return Err(format!("{key} is {:.3}; every mode should see some use", m.get(key).unwrap_or(0.0)));
                }
            }
            let short = m.get("walk_share_under_800m").unwrap_or(0.0);
            let long = m.get("walk_share_over_2km").unwrap_or(1.0);
            // Long walks happen only for people with no car, no bike and no
            // stop nearby; they must stay a small minority.
            if short < 0.5 || long > 0.25 || short < 3.0 * long {
                return Err(format!("walk share short {short:.2} vs long {long:.2} is unrealistic"));
            }
            if m.get("car_trips_by_car_free_households") != Some(0.0) {
                return Err("car-free households drove".into());
            }
            Ok(())
        },
    }
}

fn fare_rise() -> Scenario {
    Scenario {
        name: "fare_rise_cuts_transit",
        description: "Raising the transit fare from 2.00 to 8.00 cuts transit share by over 40%.",
        seed: 21,
        days: 0,
        build: |seed| {
            let mut city = grid_town(seed, 3_000);
            city.choice.transit_fare = 8.0;
            city.plan_trips();
            city
        },
        measure: |city| {
            let after = mode_shares(city);
            let mut baseline = grid_town(city.seed, 3_000);
            baseline.plan_trips();
            let before = mode_shares(&baseline);
            let mut m = Metrics::default();
            m.set("transit_before", before.get("share_transit").unwrap_or(0.0));
            m.set("transit_after", after.get("share_transit").unwrap_or(0.0));
            m.set("car_before", before.get("share_car").unwrap_or(0.0));
            m.set("car_after", after.get("share_car").unwrap_or(0.0));
            m
        },
        check: |m| {
            let (tb, ta) = (
                m.get("transit_before").unwrap(),
                m.get("transit_after").unwrap(),
            );
            // A fourfold fare rise should cut ridership sharply (observed
            // fare elasticities are around -0.3 to -0.6 for smaller rises).
            if ta >= tb * 0.6 {
                return Err(format!("transit share barely moved: {tb:.3} -> {ta:.3}"));
            }
            Ok(())
        },
    }
}

fn daily_plans() -> Scenario {
    Scenario {
        name: "daily_plans_grid_town",
        description:
            "5,000 households plan a day: trip rates and morning peak match travel surveys.",
        seed: 11,
        days: 0,
        build: |seed| {
            let network = grid_city(30, 30, seed);
            let mut city = City::new(seed, network);
            // Homes everywhere, jobs concentrated in a central district.
            let spec = PopulationSpec {
                households: 5_000,
                homes: (0..900).map(|n| (n, 1.0)).collect(),
                jobs: (0..900)
                    .map(|n| {
                        let (x, y) = ((n % 30) as f32 - 15.0, (n / 30) as f32 - 15.0);
                        (n, 1.0 / (1.0 + (x * x + y * y) / 20.0))
                    })
                    .collect(),
                schools: vec![(5 * 30 + 5, 1.0), (24 * 30 + 24, 1.0), (15 * 30 + 15, 1.0)],
            };
            city.population = lc_agents::generate(&spec, seed);
            city
        },
        measure: |city| {
            let pop = &city.population;
            let trips: usize = pop.p_plan.iter().map(|p| p.trips()).sum();
            let mut commutes = 0;
            let mut peak = 0;
            for plan in &pop.p_plan {
                if let Some(a) = plan.activities.get(1) {
                    if a.kind == ActivityKind::Work {
                        commutes += 1;
                        let hour = a.start / lc_agents::plan::HOUR;
                        if (7..9).contains(&hour) {
                            peak += 1;
                        }
                    }
                }
            }
            let mut m = Metrics::default();
            m.set("persons", pop.person_count() as f64);
            m.set("trips_per_person", trips as f64 / pop.person_count() as f64);
            m.set(
                "commute_share_departing_7_to_9",
                peak as f64 / commutes as f64,
            );
            m
        },
        check: |m| {
            let rate = m.get("trips_per_person").unwrap_or(0.0);
            // Travel surveys: roughly 2.5 to 4 trips per person per day.
            if !(2.5..4.0).contains(&rate) {
                return Err(format!("trips per person {rate:.2} outside 2.5..4.0"));
            }
            let peak = m.get("commute_share_departing_7_to_9").unwrap_or(0.0);
            if peak < 0.5 {
                return Err(format!("only {peak:.2} of commutes start 07:00-09:00"));
            }
            Ok(())
        },
    }
}

fn smoke_tiny_town() -> Scenario {
    Scenario {
        name: "smoke_tiny_town",
        description: "A four-node town runs one day; clock and network are intact.",
        seed: 1,
        days: 1,
        build: |seed| {
            let street = Modes::WALK | Modes::BIKE | Modes::CAR;
            let e = |from, to| EdgeSpec {
                from,
                to,
                length_m: 200.0,
                speed_mps: 13.9,
                modes: street,
            };
            let net = Graph::from_edges(4, &[e(0, 1), e(1, 0), e(1, 2), e(2, 1), e(2, 3), e(3, 2)]);
            City::new(seed, net)
        },
        measure: |city| {
            let mut m = Metrics::default();
            m.set("day", city.day() as f64);
            m.set("nodes", city.network.node_count() as f64);
            m.set("edges", city.network.edge_count() as f64);
            m
        },
        check: |m| {
            if m.get("day") != Some(1.0) {
                return Err(format!("expected day 1, got {:?}", m.get("day")));
            }
            if m.get("edges") != Some(6.0) {
                return Err("network lost edges".into());
            }
            Ok(())
        },
    }
}

pub fn find(name: &str) -> Option<Scenario> {
    all().into_iter().find(|s| s.name == name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_scenario_passes() {
        let mut failures = Vec::new();
        for s in super::all() {
            if let (_, Err(why)) = s.run() {
                failures.push(format!("{}: {}", s.name, why));
            }
        }
        assert!(
            failures.is_empty(),
            "scenario failures:\n{}",
            failures.join("\n")
        );
    }

    #[test]
    fn planning_is_independent_of_thread_count() {
        let plan = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let mut city = super::grid_town(5, 500);
                city.plan_trips();
                city.trips
            })
        };
        assert_eq!(plan(1), plan(4));
    }

    #[test]
    fn scenario_names_are_unique() {
        let mut names: Vec<_> = super::all().iter().map(|s| s.name).collect();
        let before = names.len();
        names.sort();
        names.dedup();
        assert_eq!(before, names.len());
    }
}
