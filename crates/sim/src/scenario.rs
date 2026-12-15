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
use lc_agents::{ActivityKind, PopulationSpec};
use lc_network::synthetic::grid_city;
use lc_network::{EdgeSpec, Graph, Modes};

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
    vec![smoke_tiny_town(), daily_plans()]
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
    fn scenario_names_are_unique() {
        let mut names: Vec<_> = super::all().iter().map(|s| s.name).collect();
        let before = names.len();
        names.sort();
        names.dedup();
        assert_eq!(before, names.len());
    }
}
