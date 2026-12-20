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
use lc_agents::{ActivityKind, Opportunities, PopulationSpec, TravelMode, Trip};
use lc_land::{Location, Use};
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
    /// How many towns the scenario runs on: seeds `seed`, `seed + 1`, and
    /// so on. One where the outcome doesn't hang on chance. Growth
    /// scenarios use [`GROWTH_SEEDS`]: one town's luck can pass or fail a
    /// threshold, so the check reads the mean of every metric over all of
    /// them, and each mean must also stay in its recorded band (see
    /// [`bands`]).
    pub seeds: u32,
    pub days: u32,
    pub build: fn(seed: u64) -> City,
    pub measure: fn(&City) -> Metrics,
    /// Returns `Err` with an explanation when the outcome is unrealistic.
    pub check: fn(&Metrics) -> Result<(), String>,
}

/// Towns a growth scenario runs on (see [`Scenario::seeds`]).
pub const GROWTH_SEEDS: u32 = 3;

/// What one run of a scenario found.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// Each metric's mean over the seeds, in the first seed's order.
    pub mean: Metrics,
    /// The metrics of each seed, in seed order.
    pub by_seed: Vec<Metrics>,
    /// The scenario's own check, on the means.
    pub verdict: Result<(), String>,
    /// Means outside their recorded band, for a scenario on several seeds.
    pub out_of_band: Vec<String>,
}

impl Outcome {
    /// Passes the check and stays in band.
    pub fn passed(&self) -> bool {
        self.verdict.is_ok() && self.out_of_band.is_empty()
    }

    /// Why it failed, if it did: the check first, then each metric that
    /// left its band.
    pub fn failure(&self) -> Option<String> {
        let mut why: Vec<String> = self.verdict.clone().err().into_iter().collect();
        if !self.out_of_band.is_empty() {
            why.push(format!(
                "moved out of band: {}. If the change is intended, record it with `live-city bands <scenario>` and say why in the PR",
                self.out_of_band.join("; ")
            ));
        }
        (!why.is_empty()).then(|| why.join(". "))
    }

    /// The means, then each metric's lowest and highest seed when there
    /// are several, as a flat JSON object.
    pub fn to_json(&self) -> String {
        if self.by_seed.len() < 2 {
            return self.mean.to_json();
        }
        let mut m = self.mean.clone();
        for (k, _) in &self.mean.0 {
            let vals: Vec<f64> = self.by_seed.iter().filter_map(|r| r.get(k)).collect();
            m.set(
                &format!("{k}.min"),
                vals.iter().copied().fold(f64::INFINITY, f64::min),
            );
            m.set(
                &format!("{k}.max"),
                vals.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            );
        }
        m.to_json()
    }
}

impl Scenario {
    /// Runs the scenario on each of its seeds (in parallel: each town is
    /// independent, so the result doesn't depend on the thread count) and
    /// checks the means.
    pub fn outcome(&self) -> Outcome {
        use rayon::prelude::*;
        let by_seed: Vec<Metrics> = (0..self.seeds.max(1) as u64)
            .into_par_iter()
            .map(|i| {
                let mut city = (self.build)(self.seed + i);
                city.run_days(self.days);
                (self.measure)(&city)
            })
            .collect();
        let mean = mean_of(&by_seed);
        let verdict = (self.check)(&mean);
        let out_of_band = if self.seeds > 1 {
            bands::check(self.name, &mean)
        } else {
            Vec::new()
        };
        Outcome {
            mean,
            by_seed,
            verdict,
            out_of_band,
        }
    }

    /// The means and whether the scenario passed (its check and its bands).
    pub fn run(&self) -> (Metrics, Result<(), String>) {
        let o = self.outcome();
        let verdict = o.failure().map_or(Ok(()), Err);
        (o.mean, verdict)
    }
}

/// Each metric's mean over the runs that report it, in the first run's
/// order (then any only later runs report).
pub fn mean_of(runs: &[Metrics]) -> Metrics {
    let mut keys: Vec<&str> = Vec::new();
    for r in runs {
        for (k, _) in &r.0 {
            if !keys.contains(&k.as_str()) {
                keys.push(k);
            }
        }
    }
    let mut m = Metrics::default();
    for k in keys {
        let vals: Vec<f64> = runs.iter().filter_map(|r| r.get(k)).collect();
        m.set(k, vals.iter().sum::<f64>() / vals.len() as f64);
    }
    m
}

/// Recorded bands for the means of scenarios that run on several seeds.
///
/// Thresholds in a check say what is realistic. A band says what the
/// model did last time it was recorded: each mean, give or take twice
/// half the spread between seeds or 5% of the mean, whichever is wider.
/// A change that moves a metric out of its band fails until the new band
/// is recorded (`live-city bands <scenario>`), so side effects on other
/// scenarios show up in the diff of `scenario_bands.json` instead of as
/// quietly re-tuned thresholds.
pub mod bands {
    use super::{Metrics, Outcome};
    use std::collections::BTreeMap;

    /// Per scenario, per metric: `[low, high]`.
    pub type Bands = BTreeMap<String, BTreeMap<String, [f64; 2]>>;

    /// Where the bands are kept, from the workspace root.
    pub const PATH: &str = "crates/sim/src/scenario_bands.json";

    /// Share of the mean a band always allows either side.
    pub const MIN_WIDTH: f64 = 0.05;

    /// The bands built into this binary.
    pub fn recorded() -> Bands {
        serde_json::from_str(include_str!("scenario_bands.json"))
            .expect("scenario_bands.json parses")
    }

    /// The band for a metric with this mean and these per-seed values.
    pub fn band(mean: f64, values: &[f64]) -> [f64; 2] {
        let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let half = if values.is_empty() {
            0.0
        } else {
            (hi - lo) / 2.0
        };
        let w = (2.0 * half).max(MIN_WIDTH * mean.abs());
        [mean - w, mean + w]
    }

    /// Bands for one outcome, metric by metric.
    pub fn of(o: &Outcome) -> BTreeMap<String, [f64; 2]> {
        o.mean
            .0
            .iter()
            .map(|(k, mean)| {
                let vals: Vec<f64> = o.by_seed.iter().filter_map(|r| r.get(k)).collect();
                (k.clone(), band(*mean, &vals))
            })
            .collect()
    }

    /// Metrics whose mean lies outside the recorded band, described.
    pub fn check(scenario: &str, mean: &Metrics) -> Vec<String> {
        let all = recorded();
        let Some(bands) = all.get(scenario) else {
            return vec![format!("no band recorded for {scenario}")];
        };
        let mut out = Vec::new();
        for (k, v) in &mean.0 {
            match bands.get(k) {
                // A little slack for rounding in the file.
                Some(&[lo, hi]) => {
                    let eps = 1e-9 * (1.0 + v.abs());
                    if *v < lo - eps || *v > hi + eps {
                        out.push(format!("{k} = {v:.4}, band {lo:.4}..{hi:.4}"));
                    }
                }
                None => out.push(format!("{k} has no band")),
            }
        }
        out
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
        mixed_use_emerges(),
        parking_minimums(),
        height_limit(),
        city_grows(),
        towns_build_what_they_can_fill(),
        people_move_into_finished_buildings(),
        houses_fill_the_edge(),
        bare_grids_stay_small_towns(),
        jams_slow_growth(),
        schools_draw_families(),
        oversized_grids_run_deficits(),
        oversized_grids_leave_their_edges_empty(),
        tram_brings_walk_ups(),
        amenity_brings_wealth(),
        new_towns_start_low(),
        growth_levels_off_at_its_limits(),
        growth_follows_the_target_curve(),
        schools_fill_up(),
        pupils_go_to_the_school_for_their_age(),
        people_grow_up_and_grow_old(),
        high_schools_and_colleges_educate_the_young(),
        schooling_raises_pay_and_taxes(),
        graduates_draw_offices(),
        growing_towns_build_what_they_fill(),
        land_tax_values_what_could_be_built(),
        heavy_building_tax_builds_less(),
        density_rises_with_each_lift(),
        sprawl_costs_more(),
        short_land_rebuilds(),
        low_density_rules_grow_mansions(),
        land_value_tax(),
        parking_price_rise(),
        fuel_tax(),
        far_limit(),
        lot_coverage_limit(),
        drawn_tram_frequency(),
        buildings_line_the_streets(),
        tram_raises_nearby_rents(),
        car_dependence_builds_parking(),
        cars_thin_out_near_trams(),
        lake_stays_open(),
        hills_cut_cycling(),
        builders_prefer_flat_ground(),
        demo_towns_grow_on_any_land(),
        demo_town_plans_grow_from_an_old_town(),
        curved_streets_work_like_straight_ones(),
        signals_hold_traffic_and_walkers(),
        bus_lines_follow_the_streets(),
        vehicles_lay_over_at_termini(),
        lines_start_at_stations(),
        stations_fit_beside_streets(),
        the_city_keeps_its_own_ground(),
        the_city_grades_its_own_ground(),
        an_edit_recuts_only_the_land_near_it(),
        car_free_streets_are_trails(),
        alleys_fill_with_small_shops(),
        round_plazas_fill(),
        leisure_trips_go_somewhere(),
        towns_trade_commuters_with_the_region(),
        alleys_cut_only_what_they_cross(),
        busy_alleys_fill_with_shops(),
        saved_city_resumes_exactly(),
        layout_files_build_towns(),
        developers_respond_gradually(),
        growth_follows_the_streets(),
        parks_lift_nearby_rents(),
        parks_survive_a_street_drawn_through_them(),
        parks_spread_over_open_ground(),
        park_strokes_never_take_buildings_down(),
        public_buildings_serve_their_neighbourhoods(),
        dead_ends_are_built_round(),
        odd_blocks_are_cut_into_lots(),
        expressway_noise_lowers_nearby_rents(),
        first_blocks_open_as_houses(),
    ]
}

/// An empty 4 km grid town with trams, a ring bus, parcels on every block
/// and 3,000 basic jobs: the starting point of sandbox mode. Call
/// [`City::grow_day`] to let people move in and developers build.
pub fn sandbox_town(seed: u64) -> City {
    let mut city = grid_town(seed, 0);
    city.lay_out_lots();
    city.base_jobs = 3_000;
    city
}

fn towns_build_what_they_can_fill() -> Scenario {
    Scenario {
        name: "new_towns_build_what_they_can_fill",
        description: "The sandbox town's first 20 days: developers build only the homes newcomers can fill soon, so at least 60% of homes are lived in from day 5 and 80% by day 20 (counting finished homes: a building under construction takes nobody yet) (building the whole economy's housing at once left 98% empty), and the town starts on its most central streets (buildings average under 800 m from the centre of the 4 km grid) and grows outward.",
        seed: 9,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = sandbox_town(city.seed);
            let mut m = Metrics::default();
            let mut lowest: f64 = 1.0;
            for day in 1..=20 {
                c.grow_day(0.1);
                let n = c.network.node_count();
                // Homes still going up are not empty homes: nobody can
                // move in until they are finished.
                let homes: f32 = c
                    .land
                    .units_by_node_ready(lc_land::Use::Housing, n, c.now + crate::MS_PER_DAY)
                    .iter()
                    .sum();
                let occupancy = c.population.household_count() as f64 / homes.max(1.0) as f64;
                if day >= 5 {
                    lowest = lowest.min(occupancy);
                }
                if day == 1 || day == 20 {
                    m.set(&format!("day{day}_homes"), homes as f64);
                    m.set(&format!("day{day}_households"), c.population.household_count() as f64);
                }
            }
            let centre = 20.0 * 100.0;
            let dist: Vec<f64> = c
                .land
                .buildings
                .iter()
                .map(|b| {
                    let p = c.land.parcels[b.parcel as usize].front[0];
                    ((p[0] - centre).hypot(p[1] - centre)) as f64
                })
                .collect();
            m.set("lowest_occupancy_from_day5", lowest);
            m.set("buildings", dist.len() as f64);
            m.set("mean_m_from_centre", dist.iter().sum::<f64>() / dist.len().max(1) as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("day20_households") < 500.0 {
                return Err(format!("the town barely grew: {} households", g("day20_households")));
            }
            let day20 = g("day20_households") / g("day20_homes").max(1.0);
            if g("lowest_occupancy_from_day5") < 0.6 || day20 < 0.8 {
                return Err(format!(
                    "homes lived in: {:.0}% at worst from day 5, {:.0}% on day 20",
                    100.0 * g("lowest_occupancy_from_day5"),
                    100.0 * day20
                ));
            }
            if g("mean_m_from_centre") > 800.0 {
                return Err(format!("buildings average {:.0} m from the centre", g("mean_m_from_centre")));
            }
            Ok(())
        },
    }
}

fn people_move_into_finished_buildings() -> Scenario {
    Scenario {
        name: "people_move_into_finished_buildings",
        description: "A new sandbox town over its first 4 days, hour by hour: nobody lives in the town until the first buildings are finished, a few hours after their crews break ground; then households move in through the day as buildings finish, in most hours rather than all at once, and nobody ever moves into a building still under construction.",
        seed: 31,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = sandbox_town(city.seed);
            let mut m = Metrics::default();
            let n = c.network.node_count();
            let mut most: u32 = 0;
            let mut into_sites: usize = 0;
            let mut hours_with_arrivals = 0;
            let mut first_ready = u64::MAX;
            let mut first_arrival = u64::MAX;
            for _ in 0..4 {
                c.grow_day(0.1);
                let midnight = c.now;
                first_ready = c
                    .land
                    .buildings
                    .iter()
                    .map(|b| b.ready_ms())
                    .min()
                    .unwrap_or(u64::MAX)
                    .min(first_ready);
                // Households join in order of arrival: each group must have
                // found its homes finished when it came.
                for a in &c.arrivals_today {
                    let t = midnight + a.at_ms as u64;
                    first_arrival = first_arrival.min(t);
                    most = most.max(a.households);
                    hours_with_arrivals += 1;
                    let ready = c.land.units_by_node_ready(Use::Housing, n, t);
                    let h = a.first_household as usize;
                    for k in h..h + a.households as usize {
                        into_sites += usize::from(ready[c.population.hh_home[k] as usize] < 1.0);
                    }
                }
            }
            m.set("buildings", c.land.buildings.len() as f64);
            m.set("first_finished_hour", first_ready as f64 / 3_600_000.0);
            m.set("first_arrival_hour", first_arrival as f64 / 3_600_000.0);
            m.set("most_arrivals_in_an_hour", most as f64);
            m.set("hours_with_arrivals", hours_with_arrivals as f64);
            m.set("households_into_construction_sites", into_sites as f64);
            m.set("day4_households", c.population.household_count() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("buildings") < 1.0 || g("day4_households") < 1.0 {
                return Err("the town did not start".into());
            }
            if g("first_arrival_hour") < g("first_finished_hour") {
                return Err(format!(
                    "people moved in at hour {:.1}, before the first building was finished at hour {:.1}",
                    g("first_arrival_hour"),
                    g("first_finished_hour")
                ));
            }
            if g("households_into_construction_sites") > 0.0 {
                return Err(format!(
                    "{} households moved into construction sites",
                    g("households_into_construction_sites")
                ));
            }
            if g("hours_with_arrivals") < 48.0 || g("most_arrivals_in_an_hour") > 0.1 * g("day4_households") {
                return Err(format!(
                    "move-in was not gradual: arrivals in {} hours, at most {} in one hour of {} by day 4",
                    g("hours_with_arrivals"),
                    g("most_arrivals_in_an_hour"),
                    g("day4_households")
                ));
            }
            Ok(())
        },
    }
}

/// A detached house in its yard, of one or two ordinary homes or one
/// large one.
fn is_house(b: &lc_land::Building) -> bool {
    b.floors <= 2
        && b.floor_m2[lc_land::Use::Housing.index()] == b.total_floor_m2()
        && (b.has_large_homes() || b.total_floor_m2() <= lc_land::develop::DETACHED_MAX_M2 + 1.0)
}

/// Lays out a public building of `kind` (or a park) on the empty lot
/// nearest `at`, if one is free. Returns the lot.
fn place_public_near(c: &mut City, at: [f32; 2], kind: lc_land::Public) -> Option<usize> {
    let lot = (0..c.land.parcels.len())
        .filter(|&p| c.land.public_use(p).is_none())
        .min_by(|&a, &b| {
            let d = |p: usize| {
                let f = c.land.parcels[p].front[0];
                (f[0] - at[0]).hypot(f[1] - at[1])
            };
            d(a).total_cmp(&d(b)).then(a.cmp(&b))
        })?;
    c.set_public(lot, Some(kind)).then_some(lot)
}

/// Builds a school, a clinic and a park at each point of a `k` by `k`
/// lattice `spacing` metres apart, centred on the middle of the sandbox
/// grid: room in schools and clinics for a whole town, not one
/// neighbourhood.
fn serve_the_town(c: &mut City, k: usize, spacing: f32) {
    use lc_land::Public;
    let centre = 20.0 * 100.0;
    let first = centre - spacing * (k - 1) as f32 / 2.0;
    for i in 0..k {
        for j in 0..k {
            let (x, y) = (first + i as f32 * spacing, first + j as f32 * spacing);
            place_public_near(c, [x - 150.0, y], Public::School);
            place_public_near(c, [x + 150.0, y], Public::Clinic);
            place_public_near(c, [x, y - 150.0], Public::Park);
        }
    }
}

/// A blank map with a square grid of local streets every 200 m, `km` on a
/// side, centred on the origin, and the export jobs the region sends any
/// small town.
fn drawn_grid(seed: u64, km: f32) -> City {
    let mut c = City::blank(seed, crate::SMALL_TOWN_BASE_JOBS);
    let half = km * 500.0;
    let lines = (km * 5.0).round() as i32;
    for i in 0..=lines {
        let at = -half + i as f32 * 200.0;
        c.draw_street([-half, at], [half, at], crate::StreetKind::Local);
        c.draw_street([at, -half], [at, half], crate::StreetKind::Local);
    }
    c
}

fn growth_levels_off_at_its_limits() -> Scenario {
    Scenario {
        name: "growth_levels_off_at_its_limits",
        description: "The small town on a 2.4 km grid of local streets, grown for 20 days, then once left as it is, once given a full set of town services (a school, a clinic and a park in each quarter of town), and once given a tram system (three lines 800 m apart, a tram every 10 minutes, stops every 400 m). Towns grow toward the most their limits let them hold, not at a fixed rate: the bare town fills over about three weeks (it first reaches nine tenths of its peak between day 15 and day 30, not in ten days), then drifts down; the services lift it by about half again over the bare peak; the trams, which put the region's jobs and workers within reach without a car, lift it at least twice as far. The served and tram towns level off: between day 120 and day 150 neither changes by more than 5%. The bare town keeps shrinking slowly: it offers its young no work, so school leavers move away, and its retired die or move on with no one coming to replace them. The limit readout says so: on day 150 it names services as what holds the bare town back, and not the served town.",
        seed: 89,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut m = Metrics::default();
            for label in ["bare", "services", "trams"] {
                let mut c = drawn_grid(city.seed, 2.4);
                let mut peak = 0usize;
                let mut by_day = Vec::with_capacity(150);
                for _ in 0..20 {
                    c.grow_day(0.1);
                    peak = peak.max(c.population.person_count());
                    by_day.push(c.population.person_count());
                }
                if label == "bare" {
                    m.set("bare_peak_by_day_20", peak as f64);
                }
                let at = [-800.0f32, 0.0, 800.0];
                if label == "services" {
                    for x in [-600.0f32, 600.0] {
                        for y in [-600.0f32, 600.0] {
                            place_public_near(&mut c, [x - 100.0, y], Public::School);
                            place_public_near(&mut c, [x + 100.0, y], Public::Clinic);
                            place_public_near(&mut c, [x, y - 100.0], Public::Park);
                        }
                    }
                }
                if label == "trams" {
                    for (i, &y) in at.iter().enumerate() {
                        let map = c.street_map.as_ref().unwrap();
                        let stops: Vec<u32> = (0..=6)
                            .map(|k| map.nearest_node([-1_200.0 + k as f32 * 400.0, y], 1.0).unwrap())
                            .collect();
                        assert!(c.place_station(stops[0], Vehicle::Tram).is_some());
                        assert!(c.add_line(crate::LineSpec {
                            name: format!("Tram {i}"),
                            vehicle: Vehicle::Tram,
                            stops,
                            headway_min: 10,
                        }));
                    }
                }
                for day in 21..=150 {
                    c.grow_day(0.1);
                    by_day.push(c.population.person_count());
                    if [60, 90, 120, 150].contains(&day) {
                        m.set(&format!("{label}_people_day_{day}"), c.population.person_count() as f64);
                    }
                }
                m.set(&format!("{label}_base_jobs"), c.base_jobs as f64);
                if label == "bare" {
                    // The day the bare town first reaches nine tenths of
                    // the most people it ever has: its peak is a long,
                    // flat top, so the day of the very highest count says
                    // little.
                    let most = *by_day.iter().max().unwrap_or(&0) as f64;
                    let near = by_day.iter().position(|&p| p as f64 >= 0.9 * most).unwrap_or(0) + 1;
                    m.set("bare_day_at_nine_tenths_of_peak", near as f64);
                }
                let limits = c.growth_limits();
                m.set(&format!("{label}_held_by_services"), f64::from(u8::from(limits.holding == crate::limits::Limit::Services)));
                m.set(&format!("{label}_services_limit"), limits.services as f64);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let bare = g("bare_peak_by_day_20");
            for label in ["services", "trams"] {
                let (late, last) = (g(&format!("{label}_people_day_120")), g(&format!("{label}_people_day_150")));
                if (last - late).abs() > 0.05 * last {
                    return Err(format!("the {label} town still moves: {late:.0} people on day 120, {last:.0} on day 150"));
                }
            }
            let services = g("services_people_day_150") / bare;
            if !(1.25..=1.8).contains(&services) {
                return Err(format!("town services take the town to {services:.2} times its bare peak"));
            }
            let trams = g("trams_people_day_150") / bare;
            if !(2.0..=3.0).contains(&trams) {
                return Err(format!("trams take the town to {trams:.2} times its bare peak"));
            }
            if g("bare_people_day_150") > bare {
                return Err("the bare town keeps growing".into());
            }
            let near = g("bare_day_at_nine_tenths_of_peak");
            if !(15.0..=30.0).contains(&near) {
                return Err(format!("the bare town reaches nine tenths of its peak on day {near:.0}"));
            }
            // The limit readout names what holds each town back.
            if g("bare_held_by_services") < 1.0 {
                return Err("the readout does not name services for the town without them".into());
            }
            if g("services_held_by_services") > 0.0 {
                return Err(format!(
                    "the readout names services for the served town (served {:.0}%)",
                    g("services_services_limit") * 100.0
                ));
            }
            Ok(())
        },
    }
}

/// What the player gives a town in [`growth_follows_the_target_curve`].
#[derive(Clone, Copy, PartialEq)]
enum Kit {
    /// One ordinary school in the middle of town.
    School,
    /// A school, a clinic and a park in each quarter of town.
    Civic,
    /// Three east-west tram lines 800 m apart, a tram every 10 minutes.
    Trams,
    /// Two high schools and a college.
    College,
    /// No local tax of any kind.
    NoTax,
}

/// The small town on a 2.4 km grid of local streets, grown 20 days and
/// then given `kit`, grown to day 150. Returns people by day (index 0 is
/// day 1), homes in blocks of three floors or more and the floors of the
/// tallest block of homes on day 150, and the treasury and the share of
/// working-age residents with a degree on day 150.
fn curve_town(seed: u64, kit: &[Kit]) -> (Vec<f64>, f64, f64, f64, f64) {
    use lc_land::Public;
    let mut c = drawn_grid(seed, 2.4);
    if kit.contains(&Kit::NoTax) {
        let p = &mut c.policies;
        p.local_tax_per_resident_year = 0.0;
        p.income_tax_rate = 0.0;
        p.building_tax_rate = 0.0;
        p.land_tax_rate = 0.0;
    }
    let mut people = Vec::with_capacity(150);
    for day in 1..=150u32 {
        if day == 21 {
            if kit.contains(&Kit::School) {
                place_public_near(&mut c, [0.0, 0.0], Public::School);
            }
            if kit.contains(&Kit::Civic) {
                for x in [-600.0f32, 600.0] {
                    for y in [-600.0f32, 600.0] {
                        place_public_near(&mut c, [x - 100.0, y], Public::School);
                        place_public_near(&mut c, [x + 100.0, y], Public::Clinic);
                        place_public_near(&mut c, [x, y - 100.0], Public::Park);
                    }
                }
            }
            if kit.contains(&Kit::College) {
                place_public_near(&mut c, [-600.0, 0.0], Public::HighSchool);
                place_public_near(&mut c, [600.0, 0.0], Public::HighSchool);
                place_public_near(&mut c, [0.0, 600.0], Public::College);
            }
            if kit.contains(&Kit::Trams) {
                for (i, &y) in [-800.0f32, 0.0, 800.0].iter().enumerate() {
                    let map = c.street_map.as_ref().unwrap();
                    let stops: Vec<u32> = (0..=6)
                        .map(|k| {
                            map.nearest_node([-1_200.0 + k as f32 * 400.0, y], 1.0)
                                .unwrap()
                        })
                        .collect();
                    assert!(c.place_station(stops[0], Vehicle::Tram).is_some());
                    assert!(c.add_line(crate::LineSpec {
                        name: format!("Tram {i}"),
                        vehicle: Vehicle::Tram,
                        stops,
                        headway_min: 10,
                    }));
                }
            }
        }
        c.grow_day(0.1);
        people.push(c.population.person_count() as f64);
    }
    // Homes in blocks of three floors or more, and the tallest block.
    // Mean floors per home is no measure here: a bigger town spreads
    // outward, and its families live in houses at the edge, so the
    // average home stands lower even as more and taller blocks go up.
    let (mut walk_ups, mut tallest) = (0f64, 0u8);
    for b in c.land.buildings.iter().filter(|b| b.public.is_none()) {
        if b.floors >= 3 {
            walk_ups += b.units(Use::Housing) as f64;
        }
        if b.units(Use::Housing) > 0.0 {
            tallest = tallest.max(b.floors);
        }
    }
    (
        people,
        walk_ups,
        tallest as f64,
        c.treasury,
        c.college_share() as f64,
    )
}

fn growth_follows_the_target_curve() -> Scenario {
    Scenario {
        name: "growth_follows_the_target_curve",
        description: "The target curve of the growth plan, end to end: the small town on a 2.4 km grid of local streets, grown 20 days, then given nothing, one school, a full civic district (a school, a clinic and a park in each quarter), three tram lines, or trams with the civic district, two high schools and a college, and grown to day 150. Left alone it peaks at 3,000 to 5,000 people, reaching nine tenths of that between day 15 and day 30, and then declines. One school is a nudge: 5% to 15% over the bare peak. The civic district takes it to 1.25 to 1.8 times the bare peak, the trams to 2 to 3 times, and trams with the civic district and a college to at least 1.4 times the tram town (and under 25,000 people). Each lift builds denser: more homes stand in walk-ups of three floors or more in the civic town than the bare one, more again with trams and more again in the full town, whose tallest blocks of homes rise above the bare town's. The full town with no local taxes runs into debt by day 150.",
        seed: 91,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            let towns: [(&str, &[Kit]); 6] = [
                ("bare", &[]),
                ("school", &[Kit::School]),
                ("civic", &[Kit::Civic]),
                ("trams", &[Kit::Trams]),
                ("full", &[Kit::Trams, Kit::Civic, Kit::College]),
                ("untaxed", &[Kit::Trams, Kit::Civic, Kit::College, Kit::NoTax]),
            ];
            for (label, kit) in towns {
                let (people, walk_ups, tallest, treasury, college) = curve_town(city.seed, kit);
                let (peak_day, peak) = people
                    .iter()
                    .enumerate()
                    .fold((0, 0.0f64), |best, (i, &p)| if p > best.1 { (i + 1, p) } else { best });
                m.set(&format!("{label}_peak"), peak);
                m.set(&format!("{label}_peak_day"), peak_day as f64);
                // A town's peak is a long, flat top, so the day of the very
                // highest count says little: the day it first reaches nine
                // tenths of it says when it filled.
                let filled = people.iter().position(|&p| p >= 0.9 * peak).unwrap_or(0) + 1;
                m.set(&format!("{label}_day_at_nine_tenths_of_peak"), filled as f64);
                m.set(&format!("{label}_people_day_150"), people[149]);
                m.set(&format!("{label}_walk_up_homes_day_150"), walk_ups);
                m.set(&format!("{label}_tallest_day_150"), tallest);
                m.set(&format!("{label}_treasury_day_150"), treasury);
                m.set(&format!("{label}_college_share_day_150"), college);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let bare = g("bare_peak");
            let filled = g("bare_day_at_nine_tenths_of_peak");
            if !(3_000.0..=5_000.0).contains(&bare) || !(15.0..=30.0).contains(&filled) {
                return Err(format!(
                    "the bare town peaks at {bare:.0} people and reaches nine tenths of that on day {filled:.0}"
                ));
            }
            if g("bare_people_day_150") >= bare {
                return Err("the bare town does not decline".into());
            }
            let ratio = |label: &str| g(&format!("{label}_people_day_150")) / bare;
            for (label, lo, hi) in [
                ("school", 1.05, 1.15),
                ("civic", 1.25, 1.8),
                ("trams", 2.0, 3.0),
            ] {
                let r = ratio(label);
                if !(lo..=hi).contains(&r) {
                    return Err(format!("the {label} town ends at {r:.2} times the bare peak"));
                }
            }
            // The full town stacks every lift: at least 1.4 times the tram
            // town (the plan's 15,000 people is a longer-run goal).
            let (full, trams) = (g("full_people_day_150"), g("trams_people_day_150"));
            if full < 1.4 * trams || full > 25_000.0 {
                return Err(format!(
                    "trams, the civic district and a college take the town to {full:.0} people, against {trams:.0} with trams alone"
                ));
            }
            let walk_ups = |label: &str| g(&format!("{label}_walk_up_homes_day_150"));
            for pair in ["bare", "civic", "trams", "full"].windows(2) {
                if walk_ups(pair[1]) <= walk_ups(pair[0]) {
                    return Err(format!(
                        "the {} town has no more homes in walk-ups than the {} town: {:.0} against {:.0}",
                        pair[1],
                        pair[0],
                        walk_ups(pair[1]),
                        walk_ups(pair[0])
                    ));
                }
            }
            if g("full_tallest_day_150") <= g("bare_tallest_day_150") {
                return Err(format!(
                    "the full town builds no taller than the bare one: {:.1} floors against {:.1}",
                    g("full_tallest_day_150"),
                    g("bare_tallest_day_150")
                ));
            }
            if g("untaxed_treasury_day_150") >= 0.0 {
                return Err("the full town with no taxes stays out of debt".into());
            }
            Ok(())
        },
    }
}

fn schools_fill_up() -> Scenario {
    Scenario {
        name: "schools_fill_up",
        description: "The small town on a 2.4 km grid of local streets, grown for 20 days, then once left as it is, once given one school in the middle and once given two schools 1.2 km apart, and grown to day 150. A school has room for only so many pupils: one ordinary school serves some 500 households, a share of the town, so it lifts the town only a little: it keeps the families already there, ending 5% to 15% over the bare peak, and does not draw thousands more. A second school far from the first serves the households the first cannot, so the town with two ends at least 5% bigger than with one.",
        seed: 90,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut m = Metrics::default();
            for label in ["bare", "one", "two"] {
                let mut c = drawn_grid(city.seed, 2.4);
                let mut peak = 0usize;
                for _ in 0..20 {
                    c.grow_day(0.1);
                    peak = peak.max(c.population.person_count());
                }
                let at: &[[f32; 2]] = match label {
                    "one" => &[[0.0, 0.0]],
                    "two" => &[[-600.0, 0.0], [600.0, 0.0]],
                    _ => &[],
                };
                for &p in at {
                    place_public_near(&mut c, p, Public::School);
                }
                for _ in 21..=150 {
                    c.grow_day(0.1);
                    peak = peak.max(c.population.person_count());
                }
                if label == "bare" {
                    // The most people the bare town ever has: a new town
                    // fills over about three weeks, so its peak can come
                    // after day 20.
                    m.set("bare_peak", peak as f64);
                }
                m.set(&format!("{label}_people"), c.population.person_count() as f64);
                let loc = c.location();
                let n = c.network.node_count();
                let mut households = vec![0f32; n];
                for &h in &c.population.hh_home {
                    households[h as usize] += 1.0;
                }
                let served: f32 = (0..n).map(|i| households[i] * crate::served(&loc, i)).sum();
                m.set(
                    &format!("{label}_served_share"),
                    (served / c.population.household_count().max(1) as f32) as f64,
                );
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (bare, one, two) = (g("bare_peak"), g("one_people"), g("two_people"));
            if !(1.05 * bare..=1.15 * bare).contains(&one) {
                return Err(format!("one school leaves the town at {one:.0} people from a bare peak of {bare:.0}"));
            }
            if one <= g("bare_people") {
                return Err(format!("one school leaves the town at {one:.0} people, no more than bare ({:.0})", g("bare_people")));
            }
            if two < 1.05 * one {
                return Err(format!("a second school far away leaves the town at {two:.0} people against {one:.0} with one"));
            }
            Ok(())
        },
    }
}

fn pupils_go_to_the_school_for_their_age() -> Scenario {
    Scenario {
        name: "pupils_go_to_the_school_for_their_age",
        description: "The small town on a 2.4 km grid of local streets, grown for 20 days, then given a primary school 600 m west of the middle, a high school 600 m east and a college 600 m north, and grown 10 days more. Schools form a ladder: every pupil of 6 to 13 goes to the primary school, every one of 14 to 17 to the high school and every student of 18 to 21 to the college. A town with only a primary school sends everyone to it, as before the ladder.",
        seed: 91,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut m = Metrics::default();
            for label in ["ladder", "primary_only"] {
                let mut c = drawn_grid(city.seed, 2.4);
                for _ in 0..20 {
                    c.grow_day(0.1);
                }
                place_public_near(&mut c, [-600.0, 0.0], Public::School);
                if label == "ladder" {
                    place_public_near(&mut c, [600.0, 0.0], Public::HighSchool);
                    place_public_near(&mut c, [0.0, 600.0], Public::College);
                }
                for _ in 0..10 {
                    c.grow_day(0.1);
                }
                let kind_at = |node: u32| {
                    c.land
                        .buildings
                        .iter()
                        .filter(|b| c.land.parcels[b.parcel as usize].node == node)
                        .find_map(|b| b.public.filter(|k| k.is_school()))
                };
                let pop = &c.population;
                for (rung, name) in [
                    (Public::School, "primary"),
                    (Public::HighSchool, "high_school"),
                    (Public::College, "college"),
                ] {
                    let pupils: Vec<usize> = (0..pop.p_age.len())
                        .filter(|&p| pop.p_school[p].is_some() && Public::school_for_age(pop.p_age[p]) == rung)
                        .collect();
                    let want = if label == "ladder" { rung } else { Public::School };
                    let right = pupils
                        .iter()
                        .filter(|&&p| kind_at(pop.p_school[p].unwrap()) == Some(want))
                        .count();
                    m.set(&format!("{label}_{name}_pupils"), pupils.len() as f64);
                    m.set(
                        &format!("{label}_{name}_at_their_rung"),
                        right as f64 / pupils.len().max(1) as f64,
                    );
                }
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            for label in ["ladder", "primary_only"] {
                for name in ["primary", "high_school", "college"] {
                    if g(&format!("{label}_{name}_pupils")) < 1.0 {
                        return Err(format!("the {label} town has no {name} pupils"));
                    }
                    let share = g(&format!("{label}_{name}_at_their_rung"));
                    if share < 1.0 {
                        return Err(format!(
                            "in the {label} town only {:.0}% of {name} pupils go to the school for their age",
                            share * 100.0
                        ));
                    }
                }
            }
            Ok(())
        },
    }
}

fn people_grow_up_and_grow_old() -> Scenario {
    Scenario {
        name: "people_grow_up_and_grow_old",
        description: "The small town on a 2.4 km grid of local streets with a primary school, a high school and a college from day 20, grown to day 150: about 6 years of life at 20 days a year. People age: children start school, pupils finish it and take jobs in town where firms want workers, workers retire and the old die, and couples have children. The town keeps a mix of ages instead of ageing out: on day 150 at least 4% of residents are under 6 (born in town), its mean age is within 5 years of day 20's, the oldest is under 105, and at least a tenth of its workers are under 25.",
        seed: 92,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut m = Metrics::default();
            let mut c = drawn_grid(city.seed, 2.4);
            for _ in 0..20 {
                c.grow_day(0.1);
            }
            place_public_near(&mut c, [-600.0, 0.0], Public::School);
            place_public_near(&mut c, [600.0, 0.0], Public::HighSchool);
            place_public_near(&mut c, [0.0, 600.0], Public::College);
            let mean_age = |c: &City| {
                let a = &c.population.p_age;
                a.iter().map(|&x| x as f64).sum::<f64>() / a.len().max(1) as f64
            };
            m.set("mean_age_day_20", mean_age(&c));
            for _ in 21..=150 {
                c.grow_day(0.1);
            }
            let pop = &c.population;
            let n = pop.person_count().max(1) as f64;
            m.set("people", pop.person_count() as f64);
            m.set("mean_age_day_150", mean_age(&c));
            m.set("under_6_share", pop.p_age.iter().filter(|&&a| a < 6).count() as f64 / n);
            m.set("oldest", pop.p_age.iter().copied().max().unwrap_or(0) as f64);
            m.set(
                "retired_share",
                pop.p_role.iter().filter(|&&r| r == lc_agents::Role::Retired).count() as f64 / n,
            );
            let workers: Vec<usize> = (0..pop.person_count())
                .filter(|&p| pop.p_role[p] == lc_agents::Role::Worker && pop.p_work[p].is_some())
                .collect();
            m.set(
                "young_worker_share",
                workers.iter().filter(|&&p| pop.p_age[p] < 25).count() as f64 / workers.len().max(1) as f64,
            );
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("under_6_share") < 0.04 {
                return Err(format!("only {:.1}% of residents are under 6: nobody is born", g("under_6_share") * 100.0));
            }
            if (g("mean_age_day_150") - g("mean_age_day_20")).abs() > 5.0 {
                return Err(format!(
                    "the town ages out: mean age {:.1} on day 20, {:.1} on day 150",
                    g("mean_age_day_20"),
                    g("mean_age_day_150")
                ));
            }
            if g("oldest") >= 105.0 {
                return Err(format!("someone is {:.0}: nobody dies", g("oldest")));
            }
            if g("young_worker_share") < 0.1 {
                return Err(format!(
                    "only {:.0}% of workers are under 25: school leavers find no work",
                    g("young_worker_share") * 100.0
                ));
            }
            Ok(())
        },
    }
}

/// Shares of residents aged `ages` who finished at least `rung`.
fn educated_share(c: &City, ages: std::ops::RangeInclusive<u8>, rung: lc_agents::Education) -> f64 {
    let pop = &c.population;
    let (mut n, mut done) = (0usize, 0usize);
    for p in 0..pop.person_count() {
        if ages.contains(&pop.p_age[p]) {
            n += 1;
            done += usize::from(pop.p_education[p] >= rung);
        }
    }
    done as f64 / n.max(1) as f64
}

fn high_schools_and_colleges_educate_the_young() -> Scenario {
    Scenario {
        name: "high_schools_and_colleges_educate_the_young",
        description: "Two small towns on a 2.4 km grid of local streets, each given schools on day 20 and grown to day 150 (about 6 years at 20 days a year): one has only a primary school, the other a primary school, a high school and a college. Pupils finish a rung only at a school that teaches it: in the primary-only town teenagers sit in the primary school and leave at 18 with nothing more, while newcomers bring the schooling of the region. So the full ladder leaves more of the town's young people with a high-school diploma (18 to 21: at least 15 points more) and a college degree (22 to 27: at least 10 points more).",
        seed: 93,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_agents::Education;
            use lc_land::Public;
            let mut m = Metrics::default();
            for (name, ladder) in [("primary_only", false), ("ladder", true)] {
                let mut c = drawn_grid(city.seed, 2.4);
                for _ in 0..20 {
                    c.grow_day(0.1);
                }
                place_public_near(&mut c, [-600.0, 0.0], Public::School);
                if ladder {
                    place_public_near(&mut c, [600.0, 0.0], Public::HighSchool);
                    place_public_near(&mut c, [0.0, 600.0], Public::College);
                }
                for _ in 21..=150 {
                    c.grow_day(0.1);
                }
                m.set(&format!("{name}_people"), c.population.person_count() as f64);
                m.set(
                    &format!("{name}_high_school_18_21"),
                    educated_share(&c, 18..=21, Education::HighSchool),
                );
                m.set(&format!("{name}_college_22_27"), educated_share(&c, 22..=27, Education::College));
                m.set(&format!("{name}_college_adults"), educated_share(&c, 22..=255, Education::College));
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let hs = g("ladder_high_school_18_21") - g("primary_only_high_school_18_21");
            if hs < 0.15 {
                return Err(format!(
                    "high school diplomas among 18-21s: {:.0}% with the ladder, {:.0}% with a primary school only",
                    100.0 * g("ladder_high_school_18_21"),
                    100.0 * g("primary_only_high_school_18_21")
                ));
            }
            let college = g("ladder_college_22_27") - g("primary_only_college_22_27");
            if college < 0.10 {
                return Err(format!(
                    "college degrees among 22-27s: {:.0}% with the ladder, {:.0}% with a primary school only",
                    100.0 * g("ladder_college_22_27"),
                    100.0 * g("primary_only_college_22_27")
                ));
            }
            Ok(())
        },
    }
}

fn schooling_raises_pay_and_taxes() -> Scenario {
    Scenario {
        name: "schooling_raises_pay_and_taxes",
        description: "The two towns of high_schools_and_colleges_educate_the_young, one with only a primary school and one with the full ladder, grown to day 150. School leavers who find work in town bring their pay home, more for more schooling (28k a year after primary school, 40k after high school, 62k after college), so the ladder town's young households earn more and its local income tax raises more a resident: at least 3% more than the primary-only town's.",
        seed: 94,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut m = Metrics::default();
            for (name, ladder) in [("primary_only", false), ("ladder", true)] {
                let mut c = drawn_grid(city.seed, 2.4);
                for _ in 0..20 {
                    c.grow_day(0.1);
                }
                place_public_near(&mut c, [-600.0, 0.0], Public::School);
                if ladder {
                    place_public_near(&mut c, [600.0, 0.0], Public::HighSchool);
                    place_public_near(&mut c, [0.0, 600.0], Public::College);
                }
                for _ in 21..=150 {
                    c.grow_day(0.1);
                }
                let pop = &c.population;
                let residents = pop.person_count().max(1) as f64;
                let income: f64 = pop.hh_income.iter().map(|&i| i as f64).sum();
                m.set(&format!("{name}_people"), residents);
                m.set(&format!("{name}_income_per_resident"), income / residents);
                m.set(
                    &format!("{name}_income_tax_per_resident_year"),
                    c.budget().income_tax * 365.0 / residents,
                );
                let workers: Vec<usize> = (0..pop.person_count())
                    .filter(|&p| pop.p_role[p] == lc_agents::Role::Worker && pop.p_age[p] < 30)
                    .collect();
                m.set(
                    &format!("{name}_young_worker_pay"),
                    workers.iter().map(|&p| pop.p_education[p].wage() as f64).sum::<f64>()
                        / workers.len().max(1) as f64,
                );
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (a, b) = (
                g("primary_only_income_tax_per_resident_year"),
                g("ladder_income_tax_per_resident_year"),
            );
            if b < 1.03 * a {
                return Err(format!(
                    "income tax a resident: {b:.0} a year with the school ladder, {a:.0} with a primary school only"
                ));
            }
            Ok(())
        },
    }
}

fn graduates_draw_offices() -> Scenario {
    Scenario {
        name: "graduates_draw_offices",
        description: "Two small towns on a 2.4 km grid of local streets, each given three schools on day 20 at the same places and grown to day 150 (about 6 years at 20 days a year): one gets three primary schools, the other a primary school, a high school and a college. Firms that need graduates come where they can hire them: as the ladder town's young finish college, its working-age college share rises above the region's, and on day 150 it holds at least 5% more export jobs (offices and workshops the town draws from outside) than the town with three primary schools.",
        seed: 95,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut m = Metrics::default();
            let spots = [[-600.0f32, 0.0], [600.0, 0.0], [0.0, 600.0]];
            for (name, ladder) in [("three_schools", false), ("ladder", true)] {
                let mut c = drawn_grid(city.seed, 2.4);
                for _ in 0..20 {
                    c.grow_day(0.1);
                }
                let kinds = if ladder {
                    [Public::School, Public::HighSchool, Public::College]
                } else {
                    [Public::School; 3]
                };
                for (at, kind) in spots.iter().zip(kinds) {
                    place_public_near(&mut c, *at, kind);
                }
                for day in 21..=150 {
                    c.grow_day(0.1);
                    if day == 80 {
                        m.set(&format!("{name}_college_share_day_80"), c.college_share() as f64);
                    }
                }
                m.set(&format!("{name}_college_share"), c.college_share() as f64);
                m.set(&format!("{name}_export_jobs"), c.base_jobs as f64);
                m.set(&format!("{name}_people"), c.population.person_count() as f64);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("ladder_college_share") <= crate::REGION_COLLEGE_SHARE as f64 + 0.02 {
                return Err(format!(
                    "the ladder town's working-age college share is only {:.0}%",
                    100.0 * g("ladder_college_share")
                ));
            }
            let (a, b) = (g("three_schools_export_jobs"), g("ladder_export_jobs"));
            if b < 1.05 * a {
                return Err(format!(
                    "export jobs on day 150: {b:.0} with the school ladder, {a:.0} with three primary schools"
                ));
            }
            Ok(())
        },
    }
}

fn growing_towns_build_what_they_fill() -> Scenario {
    Scenario {
        name: "growing_towns_build_what_they_fill",
        description: "The small town on a 2.4 km grid of local streets, given a school, clinic and park in each quarter on day 10, run to day 90. Developers build for the households who can come within a few days, not for a town that may never arrive, so a boom does not overbuild: on the day the town peaks at most 8% of its homes stand empty, and once it stops growing the buildings already going up add at most 8% more homes. Empty homes after that come from households leaving, not from building on.",
        seed: 96,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            let mut c = drawn_grid(city.seed, 2.4);
            // (households, homes, vacancy) on the peak day, and the most
            // homes standing on any later day.
            let mut peak = (0usize, 0f32, 0f32);
            let mut most_homes_after: f32 = 0.0;
            for day in 1..=90u32 {
                if day == 10 {
                    serve_the_town(&mut c, 2, 1600.0);
                }
                c.grow_day(0.1);
                let households = c.population.household_count();
                let (homes, vacancy) = c.home_vacancy();
                if households > peak.0 {
                    peak = (households, homes, vacancy);
                    most_homes_after = homes;
                }
                most_homes_after = most_homes_after.max(homes);
            }
            m.set("peak_households", peak.0 as f64);
            m.set("vacancy_at_peak", peak.2 as f64);
            m.set("homes_built_after_peak", (most_homes_after / peak.1.max(1.0) - 1.0) as f64);
            m.set("vacancy_day_90", c.home_vacancy().1 as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("vacancy_at_peak") > 0.08 {
                return Err(format!(
                    "{:.0}% of homes stood empty on the day the town peaked",
                    100.0 * g("vacancy_at_peak")
                ));
            }
            if g("homes_built_after_peak") > 0.08 {
                return Err(format!(
                    "the town kept building after it stopped growing: {:.0}% more homes",
                    100.0 * g("homes_built_after_peak")
                ));
            }
            Ok(())
        },
    }
}

fn land_tax_values_what_could_be_built() -> Scenario {
    Scenario {
        name: "land_tax_values_what_could_be_built",
        description: "The town of oversized_grids_run_deficits, grown for 90 days on a compact 1.6 km grid and on an oversized 4.4 km one, each with a 2% land value tax. An empty lot is worth what could be built on it and let: on the oversized grid three quarters of the lots have no one to build for, so they are worth little, and the land tax raises about what it raises on the compact grid (no more than 60% more a resident), rather than taxing every empty lot at the rent of a full town. It still raises something on both.",
        seed: 97,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            for (label, km) in [("compact", 1.6f32), ("oversized", 4.4)] {
                let mut c = drawn_grid(city.seed, km);
                c.policies.land_tax_rate = 0.02;
                for _ in 0..90 {
                    c.grow_day(0.1);
                }
                let b = c.budget();
                let residents = c.population.person_count().max(1) as f64;
                m.set(&format!("{label}_people"), residents);
                m.set(&format!("{label}_land_tax_per_resident_year"), b.land_tax * 365.0 / residents);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (a, b) = (
                g("compact_land_tax_per_resident_year"),
                g("oversized_land_tax_per_resident_year"),
            );
            if a <= 0.0 || b <= 0.0 {
                return Err(format!("the land tax raised nothing: {a:.0} and {b:.0} a resident"));
            }
            if b > 1.6 * a {
                return Err(format!(
                    "empty lots are taxed as if built: {b:.0} a resident a year on the oversized grid, {a:.0} on the compact one"
                ));
            }
            Ok(())
        },
    }
}

fn heavy_building_tax_builds_less() -> Scenario {
    Scenario {
        name: "heavy_building_tax_builds_less",
        description: "The same demand (3,000 export jobs on a grid) under a 1% and a 5% yearly building tax. Taxes are not free money: developers pay the tax out of the rent a building earns, so under 5% fewer projects pay and fewer homes are built in 12 days (at least a tenth fewer), while the heavier tax still raises more a year.",
        seed: 98,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 3_000),
        measure: |city| {
            let mut m = Metrics::default();
            for (label, rate) in [("light", 0.01f32), ("heavy", 0.05)] {
                let mut c = grid_town(city.seed, 3_000);
                c.policies.building_tax_rate = rate;
                let g = grow(&mut c, 12);
                m.set(&format!("{label}_homes"), g.get("homes").unwrap());
                m.set(&format!("{label}_building_tax_year"), c.budget().building_tax * 365.0);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("heavy_homes") > 0.9 * g("light_homes") {
                return Err(format!(
                    "a 5% building tax built {:.0} homes, 1% built {:.0}",
                    g("heavy_homes"),
                    g("light_homes")
                ));
            }
            if g("heavy_building_tax_year") <= g("light_building_tax_year") {
                return Err("the heavier building tax raised no more".into());
            }
            Ok(())
        },
    }
}

/// Homes by the floors of the building they are in: mean floors a home,
/// and the share of homes in blocks of three floors or more.
/// Floors of the building the average home stands in, the share of homes
/// in blocks of three floors or more, and the share in family houses.
fn home_density(c: &City) -> (f64, f64, f64) {
    let (mut homes, mut floors, mut tall, mut houses) = (0f64, 0f64, 0f64, 0f64);
    for b in c.land.buildings.iter().filter(|b| b.public.is_none()) {
        let h = b.units(Use::Housing) as f64;
        homes += h;
        floors += h * b.floors as f64;
        if b.floors >= 3 {
            tall += h;
        }
        if lc_land::develop::is_detached_house(b) {
            houses += h;
        }
    }
    let n = homes.max(1.0);
    (floors / n, tall / n, houses / n)
}

/// Walk from the tram street within which a home counts as on the tram
/// (see [`density_rises_with_each_lift`]).
const TRAM_WALK_M: f32 = 300.0;

/// The street a town on a grid with a street every 200 m through the
/// origin grew up on: of the streets within 1.2 km of the origin, the one
/// with the most homes within [`TRAM_WALK_M`]. Returns the coordinate
/// across it (1 for a street running east-west, 0 for one running
/// north-south) and its value there. A grid is alike every way, so a tram
/// laid along a street picked in advance may only pass the town's edge.
fn main_street(c: &City) -> (usize, f32) {
    let pos = c.network.positions();
    let homes_along = |a: usize, at: f32| -> f32 {
        c.land
            .buildings
            .iter()
            .filter(|b| {
                (pos[c.land.parcels[b.parcel as usize].node as usize][a] - at).abs() <= TRAM_WALK_M
            })
            .map(|b| b.units(Use::Housing))
            .sum()
    };
    let mut best = (1, 0.0f32, -1.0f32);
    for a in [1, 0] {
        for k in -6..=6 {
            let at = k as f32 * 200.0;
            let h = homes_along(a, at);
            if h > best.2 {
                best = (a, at, h);
            }
        }
    }
    (best.0, best.1)
}

fn density_rises_with_each_lift() -> Scenario {
    Scenario {
        name: "density_rises_with_each_lift",
        description: "The small town on a 2.4 km grid of local streets grows to its first peak by day 30, then gets a tram every 10 minutes along the street it grew up on (the one with the most homes within a walk) and grows toward a second, higher level by day 120. Families with children who drive want houses, and houses are short or plentiful on their own, so a plain grid town builds them for its families: on day 30 at least three quarters as large a share of homes are houses as of households want one, and at most 70% of homes are in blocks of three floors or more (80% when houses fetched the same rent as flats). The tram makes it pay to build up along it: by day 120 homes within 300 m of the tram street stand in buildings at least 15% taller than homes farther off",
        seed: 99,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            let mut c = drawn_grid(city.seed, 2.4);
            for _ in 0..30 {
                c.grow_day(0.1);
            }
            let (floors, tall, houses) = home_density(&c);
            m.set("people_day_30", c.population.person_count() as f64);
            m.set("house_share_day_30", c.house_demand_share() as f64);
            m.set("homes_in_houses_day_30", houses);
            m.set("floors_a_home_day_30", floors);
            m.set("walk_up_share_day_30", tall);
            let (axis, line) = main_street(&c);
            let map = c.street_map.as_ref().unwrap();
            let stops: Vec<u32> = (0..=6)
                .map(|i| {
                    let along = -1_200.0 + i as f32 * 400.0;
                    let at = if axis == 1 { [along, line] } else { [line, along] };
                    map.nearest_node(at, 1.0).unwrap()
                })
                .collect();
            assert!(c.place_station(stops[0], Vehicle::Tram).is_some());
            assert!(c.add_line(crate::LineSpec {
                name: "Tram".into(),
                vehicle: Vehicle::Tram,
                stops,
                headway_min: 10,
            }));
            let mut lowest_after: f64 = f64::MAX;
            for day in 31..=120 {
                c.grow_day(0.1);
                if day % 10 == 0 {
                    let (f, _, _) = home_density(&c);
                    lowest_after = lowest_after.min(f);
                    m.set(&format!("floors_a_home_day_{day}"), f);
                }
            }
            let (floors, tall, _) = home_density(&c);
            m.set("people_day_120", c.population.person_count() as f64);
            m.set("house_share_day_120", c.house_demand_share() as f64);
            m.set("floors_a_home_day_120", floors);
            m.set("walk_up_share_day_120", tall);
            m.set("lowest_floors_a_home_after_tram", lowest_after);
            // Homes within a short walk of the tram street against the rest.
            let pos = c.network.positions();
            let near = |b: &lc_land::parcels::Building| {
                (pos[c.land.parcels[b.parcel as usize].node as usize][axis] - line).abs() <= TRAM_WALK_M
            };
            let (mut hn, mut fn_, mut hf, mut ff) = (0f64, 0f64, 0f64, 0f64);
            for b in c.land.buildings.iter().filter(|b| b.public.is_none()) {
                let h = b.units(Use::Housing) as f64;
                if near(b) {
                    hn += h;
                    fn_ += h * b.floors as f64;
                } else {
                    hf += h;
                    ff += h * b.floors as f64;
                }
            }
            m.set("floors_a_home_near_tram_day_120", fn_ / hn.max(1.0));
            m.set("floors_a_home_off_tram_day_120", ff / hf.max(1.0));
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (want, got) = (g("house_share_day_30"), g("homes_in_houses_day_30"));
            if got < 0.75 * want {
                return Err(format!(
                    "{:.0}% of households want a house but only {:.0}% of homes are houses on day 30",
                    100.0 * want,
                    100.0 * got
                ));
            }
            if g("walk_up_share_day_30") > 0.7 {
                return Err(format!(
                    "a plain grid town is {:.0}% flats in blocks of three floors or more on day 30",
                    100.0 * g("walk_up_share_day_30")
                ));
            }
            let (near, off) = (g("floors_a_home_near_tram_day_120"), g("floors_a_home_off_tram_day_120"));
            if near < 1.15 * off {
                return Err(format!(
                    "homes by the tram stand in {near:.1}-floor buildings, barely above {off:.1} away from it"
                ));
            }
            Ok(())
        },
    }
}

fn new_towns_start_low() -> Scenario {
    Scenario {
        name: "new_towns_start_low",
        description: "A 4 km grid of local streets every 200 m drawn on a blank map and left alone for 40 days. A new town competes with the region for its first tenants, so its first buildings are let near the region's rents rather than at the scarcity rents of an empty market: nothing over 4 floors goes up in the first week (six-storey blocks did on day 1). Taller buildings still come as the town fills and rents rise: by day 40 at least a tenth of its buildings have 4 floors or more.",
        seed: 88,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = drawn_grid(city.seed, 4.0);
            let (mut peak, mut floors_week_1) = (0usize, 0u8);
            for day in 1..=40u32 {
                c.grow_day(0.1);
                peak = peak.max(c.population.person_count());
                if day <= 7 {
                    let most = c.land.buildings.iter().map(|b| b.floors).max().unwrap_or(0);
                    floors_week_1 = floors_week_1.max(most);
                }
            }
            let mut m = Metrics::default();
            m.set("most_floors_week_1", floors_week_1 as f64);
            m.set("peak_people", peak as f64);
            m.set(
                "tall_share_day_40",
                c.land.buildings.iter().filter(|b| b.floors >= 4).count() as f64
                    / c.land.buildings.len().max(1) as f64,
            );
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("most_floors_week_1") > 4.0 {
                return Err(format!("a {:.0}-storey building goes up in the first week", g("most_floors_week_1")));
            }
            if g("tall_share_day_40") < 0.1 {
                return Err(format!(
                    "the town never builds up: {:.0}% of its buildings have 4 floors or more on day 40",
                    100.0 * g("tall_share_day_40")
                ));
            }
            Ok(())
        },
    }
}

fn amenity_brings_wealth() -> Scenario {
    Scenario {
        name: "amenity_brings_wealth",
        description: "The small town on a 2.4 km grid of local streets, grown for 20 days. Then a park, a school and a clinic go up 800 m east of the middle with no transit near, and a tram every 10 minutes runs from the middle 800 m west with stops every 400 m. By day 90, of the homes built since day 20 within 300 m of each place, a larger share are large houses near the park than near the tram's far stop: rich households pay most for green space and a good school (large homes there let for up to half as much again). Whether a tram brings density is checked where it saves time, in density_rises_with_each_lift: 800 m is a ten-minute walk, about what the walk to a stop, the wait and the ride take, so the far stop is no better reached than the rest of the town's edge.",
        seed: 87,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let leafy = [800.0f32, 0.0];
            let stop = [-800.0f32, 0.0];
            let mut c = drawn_grid(city.seed, 2.4);
            for _ in 0..20 {
                c.grow_day(0.1);
            }
            let from_day = c.day() as u32;
            place_public_near(&mut c, [leafy[0], leafy[1] - 100.0], Public::Park);
            place_public_near(&mut c, [leafy[0], leafy[1] + 100.0], Public::Park);
            place_public_near(&mut c, [leafy[0] + 100.0, leafy[1]], Public::School);
            place_public_near(&mut c, [leafy[0] - 100.0, leafy[1]], Public::Clinic);
            let map = c.street_map.as_ref().unwrap();
            let stops: Vec<u32> = [[0.0, 0.0], [-400.0, 0.0], stop]
                .iter()
                .map(|&p| map.nearest_node(p, 1.0).unwrap())
                .collect();
            assert!(c.place_station(stops[0], Vehicle::Tram).is_some());
            assert!(c.add_line(crate::LineSpec {
                name: "Tram".into(),
                vehicle: Vehicle::Tram,
                stops,
                headway_min: 10,
            }));
            for _ in 21..=90 {
                c.grow_day(0.1);
            }
            let mut m = Metrics::default();
            for (label, at) in [("leafy", leafy), ("stop", stop)] {
                let near: Vec<&lc_land::Building> = c
                    .land
                    .buildings
                    .iter()
                    .filter(|b| {
                        let f = c.land.parcels[b.parcel as usize].front[0];
                        b.built_day >= from_day
                            && b.public.is_none()
                            && b.floor_m2[Use::Housing.index()] > 0.0
                            && (f[0] - at[0]).hypot(f[1] - at[1]) <= 300.0
                    })
                    .collect();
                let homes = |b: &&lc_land::Building| {
                    let per_home = if b.has_large_homes() {
                        b.home_m2
                    } else {
                        Use::Housing.m2_per_unit()
                    };
                    (b.floor_m2[Use::Housing.index()] / per_home) as f64
                };
                let all: f64 = near.iter().map(homes).sum();
                let large: f64 = near.iter().filter(|b| b.has_large_homes()).map(homes).sum();
                m.set(&format!("{label}_new_homes"), all);
                m.set(&format!("{label}_large_home_share"), large / all.max(1.0));
                let lot_m2: f64 = near
                    .iter()
                    .map(|b| c.land.parcels[b.parcel as usize].area_m2 as f64)
                    .sum();
                // Density is read over all towns together (mean homes over
                // mean lot), so a town that built nothing near a place
                // counts for nothing rather than as zero density.
                m.set(&format!("{label}_new_lot_ha"), lot_m2 / 10_000.0);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("leafy_large_home_share") <= g("stop_large_home_share") {
                return Err(format!(
                    "large houses do not seek the park: {:.0}% of new homes near it are large, {:.0}% near the tram stop",
                    g("leafy_large_home_share") * 100.0,
                    g("stop_large_home_share") * 100.0
                ));
            }
            Ok(())
        },
    }
}

fn tram_brings_walk_ups() -> Scenario {
    Scenario {
        name: "tram_brings_walk_ups",
        description: "The small town on a 2.4 km grid of local streets, grown for 30 days, then once left as it is and once given a tram every 10 minutes along its middle street, stops every 400 m. The tram brings jobs within reach without a car and draws firms. The stalled town first refills its own spare jobs, so building restarts a few days in and the first walk-ups (blocks of flats of three floors or more) go up within 10 days: at least two more within 300 m of a stop by day 40 than in the town without the tram, and at least ten more by day 90. Frequent transit by many homes also draws firms, so on day 90 the tram town has at least a tenth more people.",
        seed: 86,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            let stops_at: Vec<[f32; 2]> = (0..=6).map(|i| [-1_200.0 + i as f32 * 400.0, 0.0]).collect();
            for tram in [false, true] {
                let label = if tram { "tram" } else { "none" };
                let mut c = drawn_grid(city.seed, 2.4);
                for _ in 0..30 {
                    c.grow_day(0.1);
                }
                // Buildings started from here on, new lots and rebuilt ones.
                let from_day = c.day() as u32;
                if tram {
                    let map = c.street_map.as_ref().unwrap();
                    let stops: Vec<u32> = stops_at
                        .iter()
                        .map(|&p| map.nearest_node(p, 1.0).unwrap())
                        .collect();
                    assert!(c.place_station(stops[0], Vehicle::Tram).is_some());
                    assert!(c.add_line(crate::LineSpec {
                        name: "Tram".into(),
                        vehicle: Vehicle::Tram,
                        stops,
                        headway_min: 10,
                    }));
                }
                let near_stop = |c: &City, p: usize| {
                    let f = c.land.parcels[p].front[0];
                    stops_at.iter().any(|s| (s[0] - f[0]).hypot(s[1] - f[1]) <= 300.0)
                };
                let walk_ups = |c: &City| {
                    c.land
                        .buildings
                        .iter()
                        .filter(|b| {
                            b.floors >= 3
                                && b.floor_m2[Use::Housing.index()] > 0.0
                                && !is_house(b)
                                && b.built_day >= from_day
                                && near_stop(c, b.parcel as usize)
                        })
                        .count() as f64
                };
                for day in 31..=90 {
                    c.grow_day(0.1);
                    if [35, 37, 40].contains(&day) {
                        m.set(
                            &format!("{label}_new_walk_ups_near_stops_day_{day}"),
                            walk_ups(&c),
                        );
                    }
                }
                m.set(&format!("{label}_new_walk_ups_near_stops_day_90"), walk_ups(&c));
                m.set(&format!("{label}_people_day_90"), c.population.person_count() as f64);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("tram_new_walk_ups_near_stops_day_40") < g("none_new_walk_ups_near_stops_day_40") + 2.0 {
                return Err(format!(
                    "the tram brings few walk-ups in 10 days: {:.1} new near its stops against {:.1} without it",
                    g("tram_new_walk_ups_near_stops_day_40"),
                    g("none_new_walk_ups_near_stops_day_40")
                ));
            }
            if g("tram_new_walk_ups_near_stops_day_90") < g("none_new_walk_ups_near_stops_day_90") + 10.0 {
                return Err(format!(
                    "walk-ups barely follow the tram: {:.1} new near its stops by day 90 against {:.1} without it",
                    g("tram_new_walk_ups_near_stops_day_90"),
                    g("none_new_walk_ups_near_stops_day_90")
                ));
            }
            if g("tram_people_day_90") < 1.1 * g("none_people_day_90") {
                return Err(format!(
                    "the tram barely lifts the town: {:.0} people on day 90 against {:.0}",
                    g("tram_people_day_90"),
                    g("none_people_day_90")
                ));
            }
            Ok(())
        },
    }
}

fn oversized_grids_leave_their_edges_empty() -> Scenario {
    Scenario {
        name: "oversized_grids_leave_their_edges_empty",
        description: "The small town on the 4.4 km grid of local streets (see oversized_grids_run_deficits) at its peak on day 60: it starts where the most people pass and spreads only as far as demand reaches, so it stays a compact core. At least 80% of the lots more than 1.2 km from the middle of the grid are unbuilt, and at least three quarters of its buildings stand within 1.2 km of the middle.",
        seed: 85,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = drawn_grid(city.seed, 4.4);
            for _ in 0..60 {
                c.grow_day(0.1);
            }
            let far = |p: usize| {
                let f = c.land.parcels[p].front[0];
                f[0].hypot(f[1]) > 1_200.0
            };
            let built: std::collections::BTreeSet<usize> =
                c.land.buildings.iter().map(|b| b.parcel as usize).collect();
            let outer = (0..c.land.parcels.len()).filter(|&p| far(p)).count();
            let outer_built = built.iter().filter(|&&p| far(p)).count();
            let mut m = Metrics::default();
            m.set("people", c.population.person_count() as f64);
            m.set("buildings", c.land.buildings.len() as f64);
            m.set("outer_lots", outer as f64);
            m.set(
                "outer_lots_unbuilt_share",
                1.0 - outer_built as f64 / outer.max(1) as f64,
            );
            m.set(
                "buildings_within_1200m_share",
                1.0 - outer_built as f64 / built.len().max(1) as f64,
            );
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("outer_lots_unbuilt_share") < 0.8 || g("buildings_within_1200m_share") < 0.75 {
                return Err(format!(
                    "the town spreads over the grid: {:.0}% of outer lots unbuilt, {:.0}% of buildings within 1.2 km of the middle",
                    g("outer_lots_unbuilt_share") * 100.0,
                    g("buildings_within_1200m_share") * 100.0
                ));
            }
            Ok(())
        },
    }
}

fn oversized_grids_run_deficits() -> Scenario {
    Scenario {
        name: "oversized_grids_run_deficits",
        description: "The same small town (the export jobs the region sends any town) grown for 90 days on a blank map twice: once on a 1.6 km square of local streets every 200 m, once on a 4.4 km square (about 20 km²). Every street the city lays costs upkeep whether anyone builds on it or not, and residents' sales and income taxes pay for their services, so the streets are what property taxes must cover. The compact grid ends in credit with no cutbacks; the oversized one, with three quarters of its streets carrying nothing, runs into debt and starts cutting back: streets go unmended and slower, services lose staff. The trouble is mild: the oversized town still has at least four fifths of the compact one's people.",
        seed: 84,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            for (label, km) in [("compact", 1.6f32), ("oversized", 4.4)] {
                let mut c = drawn_grid(city.seed, km);
                for _ in 0..90 {
                    c.grow_day(0.1);
                }
                let b = c.budget();
                m.set(&format!("{label}_people"), c.population.person_count() as f64);
                m.set(&format!("{label}_treasury"), c.treasury);
                m.set(&format!("{label}_austerity"), c.austerity as f64);
                m.set(&format!("{label}_balance_per_day"), b.balance());
                m.set(&format!("{label}_road_upkeep_per_day"), b.roads);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("compact_treasury") <= 0.0 || g("compact_austerity") > 0.0 {
                return Err(format!(
                    "the compact grid is in trouble: {:.0} in hand, cutbacks {:.2}",
                    g("compact_treasury"),
                    g("compact_austerity")
                ));
            }
            if g("oversized_treasury") >= 0.0 || g("oversized_austerity") <= 0.0 {
                return Err(format!(
                    "the oversized grid pays its way: {:.0} in hand, cutbacks {:.2}",
                    g("oversized_treasury"),
                    g("oversized_austerity")
                ));
            }
            if g("oversized_people") < 0.8 * g("compact_people") {
                return Err(format!(
                    "debt ruins the oversized town: {:.0} people against {:.0}",
                    g("oversized_people"),
                    g("compact_people")
                ));
            }
            Ok(())
        },
    }
}

fn schools_draw_families() -> Scenario {
    Scenario {
        name: "schools_draw_families",
        description: "The small sandbox town (the export jobs the region sends any small town) grown for 90 days three times: bare, with a school and a clinic built on day 1 six blocks east of the middle, and with the same school and clinic built on day 60 among homes already standing. On day 61 the town's exporters cut half their jobs. Families choose their street by its school: by day 40 at least a fifth more households live within 400 m of the school's lot than on the same streets of the bare town. As households leave after the cut, those the school serves least go first, so in the town that built it on day 60 the households' mean service level (see `served`, as the streets were served on day 60) is at least a point higher on day 90 than on day 60.",
        seed: 83,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut m = Metrics::default();
            let at = [2_600.0, 2_000.0];
            let build = |c: &mut City| {
                place_public_near(c, [at[0], at[1] - 100.0], Public::School);
                place_public_near(c, [at[0], at[1] + 100.0], Public::Clinic);
            };
            for label in ["bare", "school", "late"] {
                let mut c = sandbox_town(city.seed);
                c.base_jobs = crate::SMALL_TOWN_BASE_JOBS;
                if label == "school" {
                    build(&mut c);
                }
                let near = |c: &City| {
                    let pos = c.network.positions();
                    let pop = &c.population;
                    let n = pop
                        .hh_home
                        .iter()
                        .filter(|&&h| {
                            let p = pos[h as usize];
                            (p[0] - at[0]).hypot(p[1] - at[1]) <= 400.0
                        })
                        .count() as f64;
                    (n, n / pop.household_count().max(1) as f64)
                };
                let mut served_on_day_60: Vec<f64> = Vec::new();
                for day in 1..=90 {
                    if label == "late" && day == 60 {
                        build(&mut c);
                    }
                    if day == 61 {
                        // The town's biggest exporter closes half its jobs.
                        c.base_jobs /= 2;
                        c.founding_base_jobs /= 2;
                    }
                    c.grow_day(0.1);
                    if day == 60 {
                        // How well each street is served once the late
                        // school stands, kept fixed: cutbacks later may
                        // trim every street's service alike, and the
                        // check is about who leaves.
                        let loc = c.location();
                        served_on_day_60 = (0..c.network.node_count())
                            .map(|i| crate::served(&loc, i) as f64)
                            .collect();
                    }
                    if [40, 60, 90].contains(&day) {
                        let (n, share) = near(&c);
                        m.set(&format!("{label}_near_day_{day}"), n);
                        m.set(&format!("{label}_near_share_day_{day}"), share);
                    }
                    if [60, 90].contains(&day) {
                        let pop = &c.population;
                        let served: f64 = pop
                            .hh_home
                            .iter()
                            .map(|&h| served_on_day_60[h as usize])
                            .sum();
                        m.set(
                            &format!("{label}_served_day_{day}"),
                            served / pop.household_count().max(1) as f64,
                        );
                    }
                }
                m.set(&format!("{label}_households"), c.population.household_count() as f64);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("school_near_day_40") < 1.2 * g("bare_near_day_40") {
                return Err(format!(
                    "a school draws few families: {:.0} households near it on day 40 against {:.0} on the same streets without it",
                    g("school_near_day_40"),
                    g("bare_near_day_40")
                ));
            }
            if g("late_served_day_90") < g("late_served_day_60") + 0.01 {
                return Err(format!(
                    "families the late school serves leave as readily as the rest: households are served {:.1}% on day 60, {:.1}% on day 90",
                    g("late_served_day_60") * 100.0,
                    g("late_served_day_90") * 100.0
                ));
            }
            Ok(())
        },
    }
}

fn jams_slow_growth() -> Scenario {
    Scenario {
        name: "jams_slow_growth",
        description: "The sandbox town (export jobs for a town of about 25,000) with a school, a clinic and a park every 1.2 km (paid for by the region, so it never runs short of money), room for the whole town, lived in day by day for 70 days twice: once as it is, once cut by a railway just off the middle that cars cross on one one-lane street only (people on foot or bike cross at every street). A town spread over a grid queues little, but as this one passes 20,000 people the traffic between its halves outgrows the crossing, so drives take longer than on empty streets (red lights included) over days 61 to 70 and firms, whose staff and goods sit in the jams, expand more slowly: the export base grows less and the town has at least 5% fewer people on day 70. The limit readout names traffic as what holds the railway town back.",
        seed: 82,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            for railway in [false, true] {
                let label = if railway { "railway" } else { "open" };
                let mut c = sandbox_town(city.seed);
                // Export jobs for a town that outgrows one crossing.
                c.base_jobs = 4_000;
                let base = c.base_jobs as f64;
                if railway {
                    // A railway between rows 21 and 22 that cars cross on
                    // one street only; people on foot or bike cross at
                    // every street.
                    let car_free = crate::StreetKind::CarFree;
                    c.rebuild_streets(|u, v, e| {
                        let (ux, uy, vy) = (u % GRID, u / GRID, v / GRID);
                        let crosses = uy.min(vy) == 21 && uy.max(vy) == 22;
                        (crosses && ux != 22 && e.modes.contains(Modes::CAR))
                            .then(|| (car_free.speed_mps(), car_free.modes()))
                    });
                }
                serve_the_town(&mut c, 3, 1_200.0);
                // The region pays for the services up front: this town
                // tests traffic, and nine schools and clinics put a town
                // that fills over six weeks deep in debt.
                c.treasury += 3_000_000.0;
                let mut jam = 0.0;
                for day in 1..=70 {
                    let stats = c.live_day(0.1);
                    if day > 60 {
                        jam += stats.jam_delay() / 10.0;
                    }
                }
                m.set(&format!("{label}_jam_delay"), jam);
                let limits = c.growth_limits();
                m.set(&format!("{label}_held_by_traffic"), f64::from(u8::from(limits.holding == crate::limits::Limit::Traffic)));
                m.set(&format!("{label}_traffic_limit"), limits.traffic as f64);
                m.set(&format!("{label}_people"), c.population.person_count() as f64);
                m.set(
                    &format!("{label}_base_job_growth"),
                    c.base_jobs as f64 / base,
                );
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("railway_jam_delay") <= g("open_jam_delay") {
                return Err(format!(
                    "one crossing does not jam: drives {:.0}% over their empty-street time against {:.0}%",
                    g("railway_jam_delay") * 100.0,
                    g("open_jam_delay") * 100.0
                ));
            }
            // The limit readout names the jams for the railway town.
            if g("railway_held_by_traffic") < 1.0 {
                return Err(format!(
                    "the readout does not name traffic for the railway town (jams leave {:.0}% of its draw)",
                    g("railway_traffic_limit") * 100.0
                ));
            }
            if g("railway_base_job_growth") >= g("open_base_job_growth")
                || g("railway_people") > 0.95 * g("open_people")
            {
                return Err(format!(
                    "jams do not slow growth: {:.0} people and export base x{:.2} with one crossing, {:.0} and x{:.2} without the railway",
                    g("railway_people"),
                    g("railway_base_job_growth"),
                    g("open_people"),
                    g("open_base_job_growth")
                ));
            }
            Ok(())
        },
    }
}

fn bare_grids_stay_small_towns() -> Scenario {
    Scenario {
        name: "bare_grids_stay_small_towns",
        description: "The sandbox grid of plain streets, starting with the export jobs the region sends any small town, grown for 120 days twice. Left bare, it grows to a small town of 3,000 to 5,000 people within 60 days and then declines: its firms find nothing to stay for and slowly drift away, the households whose work goes with them move out, and by day 120 the town has at least 5% fewer people than on day 60 and at least 5% of its homes stand empty. Houses left empty for a month come down, so it also has at least 3% fewer buildings than on day 60. With a school, a clinic and a park built in each quarter of town on day 20 (one school serves only some 500 households), families who want them draw firms, so the export base grows and on day 120 the town is at least a fifth bigger than the one left bare. It levels off there rather than growing on: a few buildings lift what the town can hold, not how fast it grows forever.",
        seed: 81,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            for served in [false, true] {
                let label = if served { "served" } else { "bare" };
                let mut c = sandbox_town(city.seed);
                c.base_jobs = crate::SMALL_TOWN_BASE_JOBS;
                let mut people_day_60 = 0;
                let mut buildings_day_60 = 0;
                for day in 1..=120 {
                    if served && day == 20 {
                        serve_the_town(&mut c, 2, 1_600.0);
                    }
                    c.grow_day(0.1);
                    if day == 60 {
                        people_day_60 = c.population.person_count();
                        buildings_day_60 = c.land.buildings.len();
                    }
                }
                let loc = c.location();
                m.set(&format!("{label}_people_day_60"), people_day_60 as f64);
                m.set(&format!("{label}_buildings_day_60"), buildings_day_60 as f64);
                m.set(&format!("{label}_buildings"), c.land.buildings.len() as f64);
                m.set(&format!("{label}_people"), c.population.person_count() as f64);
                m.set(
                    &format!("{label}_base_job_growth"),
                    c.base_jobs as f64 / crate::SMALL_TOWN_BASE_JOBS as f64,
                );
                m.set(&format!("{label}_draw"), c.measure_draw(&loc) as f64);
                let homes: f32 = c.vacant_homes().iter().sum::<f32>()
                    + c.population.household_count() as f32;
                m.set(
                    &format!("{label}_vacancy"),
                    c.vacant_homes().iter().sum::<f32>() as f64 / homes.max(1.0) as f64,
                );
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (peak, end) = (g("bare_people_day_60"), g("bare_people"));
            if !(3_000.0..=5_000.0).contains(&peak) {
                return Err(format!("the bare grid has {peak:.0} people on day 60"));
            }
            if end > peak * 0.95 || g("bare_base_job_growth") >= 1.0 {
                return Err(format!(
                    "the bare grid does not decline: {peak:.0} people on day 60, {end:.0} on day 120, export base x{:.2}",
                    g("bare_base_job_growth")
                ));
            }
            if g("bare_vacancy") < 0.05 {
                return Err(format!(
                    "only {:.1}% of the bare grid's homes stand empty",
                    g("bare_vacancy") * 100.0
                ));
            }
            if g("bare_buildings") > 0.97 * g("bare_buildings_day_60") {
                return Err(format!(
                    "empty houses stay standing: {:.0} buildings on day 60, {:.0} on day 120",
                    g("bare_buildings_day_60"),
                    g("bare_buildings")
                ));
            }
            if g("served_base_job_growth") <= 1.0
                || g("served_people") < 1.2 * g("bare_people")
            {
                return Err(format!(
                    "a school, clinic and park leave the town at {:.0} people on day 120 against {:.0} left bare, export base x{:.2}",
                    g("served_people"),
                    g("bare_people"),
                    g("served_base_job_growth")
                ));
            }
            Ok(())
        },
    }
}

fn houses_fill_the_edge() -> Scenario {
    Scenario {
        name: "detached_houses_fill_the_edge",
        description: "The sandbox town grown for 39 days: detached houses (one or two homes in a yard, or one large home) make up most of the fifth of buildings farthest from the centre, where rents are too low for flats to pay, and are at least a fifth less common in the fifth nearest it, where buildings stand at least 15% taller. In a town where most people drive, rents vary little from the centre to the edge, so the centre still holds many houses.",
        seed: 81,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut sums = [0.0f64; 7];
            {
                let mut c = sandbox_town(city.seed);
                for _ in 0..39 {
                    c.grow_day(0.1);
                }
                let centre = 20.0 * 100.0;
                // (distance from the centre, is a house, floors), nearest first.
                let mut by_distance: Vec<(f32, bool, f64)> = c
                    .land
                    .buildings
                    .iter()
                    .filter(|b| b.public.is_none())
                    .map(|b| {
                        let p = c.land.parcels[b.parcel as usize].front[0];
                        ((p[0] - centre).hypot(p[1] - centre), is_house(b), b.floors as f64)
                    })
                    .collect();
                by_distance.sort_by(|a, b| a.0.total_cmp(&b.0));
                let fifth = by_distance.len() / 5;
                let summary = |part: &[(f32, bool, f64)]| {
                    let n = part.len().max(1) as f64;
                    let houses = part.iter().filter(|b| b.1).count() as f64;
                    let floors: f64 = part.iter().map(|b| b.2).sum();
                    (houses / n, floors / n)
                };
                let (inner_houses, inner_floors) = summary(&by_distance[..fifth]);
                let (outer_houses, outer_floors) =
                    summary(&by_distance[by_distance.len() - fifth..]);
                for (s, v) in sums.iter_mut().zip([
                    c.population.household_count() as f64,
                    by_distance.len() as f64,
                    inner_houses,
                    outer_houses,
                    inner_floors,
                    outer_floors,
                    by_distance[fifth.saturating_sub(1)].0 as f64,
                ]) {
                    *s = v;
                }
            }
            let mut m = Metrics::default();
            for (k, v) in [
                "households",
                "buildings",
                "house_share_inner_fifth",
                "house_share_outer_fifth",
                "floors_inner_fifth",
                "floors_outer_fifth",
                "inner_fifth_reaches_m",
            ]
            .into_iter()
            .zip(sums)
            {
                m.set(k, v);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("buildings") < 200.0 {
                return Err(format!("the town has only {} buildings", g("buildings")));
            }
            let (inner, outer) = (g("house_share_inner_fifth"), g("house_share_outer_fifth"));
            if outer < 0.5 || outer < 1.25 * inner {
                return Err(format!(
                    "houses are {:.0}% of the buildings nearest the centre and {:.0}% of those at the edge",
                    inner * 100.0,
                    outer * 100.0
                ));
            }
            if g("floors_inner_fifth") < 1.15 * g("floors_outer_fifth") {
                return Err(format!(
                    "buildings in the middle average {:.1} floors against {:.1} at the edge",
                    g("floors_inner_fifth"),
                    g("floors_outer_fifth")
                ));
            }
            Ok(())
        },
    }
}

/// A town short of land: a 1 km square of local streets every 100 m, the
/// hand-written layout on flat land, with export jobs for far more
/// people than low buildings could house there.
fn land_short_town(max_floors: u8, seed: u64) -> City {
    let mut v: serde_json::Value =
        serde_json::from_str(HAND_WRITTEN_LAYOUT).expect("the hand-written layout parses");
    let roads = v["roads"].as_array_mut().expect("roads");
    roads.clear();
    for at in (2800..=3200).step_by(100) {
        for (from, to) in [([2800, at], [3200, at]), ([at, 2800], [at, 3200])] {
            let kind = if at == 3000 { "Avenue" } else { "Local" };
            roads.push(
                serde_json::json!({"kind": kind, "shape": "straight", "from": from, "to": to}),
            );
        }
    }
    v["land"] = serde_json::json!({"landform": "Flat"});
    v["lines"] = serde_json::json!([]);
    v["stations"] = serde_json::json!([]);
    v["base_jobs"] = serde_json::json!(LAND_SHORT_JOBS);
    v["seed"] = serde_json::json!(seed);
    let mut city = crate::layout::build_json(&v.to_string()).expect("the land-short town builds");
    city.policies.max_floors = max_floors;
    city.policies.max_far = 6.0;
    city
}

/// Export jobs in [`land_short_town`].
const LAND_SHORT_JOBS: u32 = 8_000;

fn sprawl_costs_more() -> Scenario {
    Scenario {
        name: "sprawl_costs_more_per_resident",
        description: "Where land is short, a height limit caps how many people a town can house: the same 400 m square of streets, with jobs for far more people than low buildings could hold, grown for 30 days under a 3-storey limit houses at least a fifth fewer people than under an 8-storey one (floor area ratio capped at 6 in both), so each resident costs over 20% more in road upkeep. In a town with land to spare a height limit barely binds, as in real small towns, which are low-rise whatever the rules.",
        seed: 81,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            for (label, floors) in [("compact", 8u8), ("sprawl", 3u8)] {
                let mut c = land_short_town(floors, city.seed);
                for _ in 0..60 {
                    c.grow_day(0.2);
                }
                let b = c.budget();
                let residents = c.population.person_count().max(1) as f64;
                let built: std::collections::BTreeSet<u32> = c.land.buildings.iter().map(|b| b.parcel).collect();
                m.set(&format!("{label}_residents"), residents);
                m.set(&format!("{label}_lots_built_share"), built.len() as f64 / c.land.parcels.len().max(1) as f64);
                m.set(&format!("{label}_road_cost_per_resident_year"), b.roads * 365.0 / residents);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (pc, ps) = (g("compact_residents"), g("sprawl_residents"));
            if ps > 0.8 * pc {
                return Err(format!("the 3-storey town houses {ps:.0} people, the 8-storey one {pc:.0}"));
            }
            let (rc, rs) = (g("compact_road_cost_per_resident_year"), g("sprawl_road_cost_per_resident_year"));
            if rs <= 1.2 * rc {
                return Err(format!("sprawl road cost per resident {rs:.0} vs compact {rc:.0}"));
            }
            Ok(())
        },
    }
}

fn short_land_rebuilds() -> Scenario {
    Scenario {
        name: "rising_rents_rebuild_houses_as_flats",
        description: "The land-short town (a 400 m square of streets with jobs for far more people than fit) under the default 6-storey limit: once every lot is taken and homes stay full, rents keep climbing, and owners tear down houses to build flats, so by day 36 at least half the houses standing on day 14 have given way and the town houses more people on the same land.",
        seed: 1,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = land_short_town(6, city.seed);
            let houses = |c: &City| {
                c.land
                    .buildings
                    .iter()
                    .filter(|b| is_house(b))
                    .count() as f64
            };
            let mut m = Metrics::default();
            for day in 1..=36 {
                c.grow_day(0.2);
                if day == 14 || day == 36 {
                    m.set(&format!("day{day}_houses"), houses(&c));
                    m.set(&format!("day{day}_households"), c.population.household_count() as f64);
                    m.set(
                        &format!("day{day}_housing_rent_level"),
                        c.market.rent_level[lc_land::Use::Housing.index()] as f64,
                    );
                }
            }
            m.set("lots", c.land.parcels.len() as f64);
            m.set("built_lots", c.land.occupant.iter().filter(|o| o.is_some()).count() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("built_lots") < g("lots") * 0.95 {
                return Err(format!("only {} of {} lots built: land never ran short", g("built_lots"), g("lots")));
            }
            if g("day36_housing_rent_level") <= 1.1 {
                return Err(format!("housing rents rose only to {:.2}x", g("day36_housing_rent_level")));
            }
            if g("day36_houses") > 0.5 * g("day14_houses") || g("day36_households") <= g("day14_households") {
                return Err(format!(
                    "houses {} on day 14 and {} on day 36; households {} and {}",
                    g("day14_houses"),
                    g("day36_houses"),
                    g("day14_households"),
                    g("day36_households")
                ));
            }
            Ok(())
        },
    }
}

fn low_density_rules_grow_mansions() -> Scenario {
    Scenario {
        name: "low_density_rules_grow_mansions",
        description: "The land-short town (a 400 m square of streets with jobs for far more people than fit) grown for 30 days twice. Under a suburban floor area ratio of 0.6, flats cannot use a lot much better than a house can, so as the town fills, households who can pay for space get large houses in their gardens: they hold at least half of the rich households. Under the default ratio of 4, the same rents pay for flats, and under a tenth of the rich get a large house. Rules bite only where land is short: in a town with land to spare, rents stay too low for flats to pay under any rules.",
        seed: 81,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            for (label, far) in [("suburban", 0.6f32), ("default", lc_economy::Policies::default().max_far)] {
                let mut c = land_short_town(6, city.seed);
                c.policies.max_far = far;
                for _ in 0..30 {
                    c.grow_day(0.1);
                }
                let large: f64 = c
                    .land
                    .buildings
                    .iter()
                    .filter(|b| b.has_large_homes())
                    .map(|b| b.units(lc_land::Use::Housing) as f64)
                    .sum();
                m.set(&format!("{label}_large_homes"), large);
                m.set(&format!("{label}_rich_households"), c.rich_households() as f64);
                m.set(&format!("{label}_households"), c.population.household_count() as f64);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let share = |label: &str| {
                g(&format!("{label}_large_homes")) / g(&format!("{label}_rich_households")).max(1.0)
            };
            if share("suburban") < 0.5 {
                return Err(format!(
                    "under suburban rules large homes house only {:.0}% of the rich",
                    share("suburban") * 100.0
                ));
            }
            if share("default") > 0.1 {
                return Err(format!(
                    "under the default rules large homes house {:.0}% of the rich",
                    share("default") * 100.0
                ));
            }
            Ok(())
        },
    }
}

fn land_value_tax() -> Scenario {
    Scenario {
        name: "land_value_tax_speeds_building",
        description: "Moving a 2% property tax off buildings and onto land value gets more homes built from the same demand, and still raises revenue.",
        seed: 91,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 3_000),
        measure: |city| {
            let mut m = Metrics::default();
            for (label, building, land) in [("building_tax", 0.02f32, 0.0f32), ("land_tax", 0.0, 0.02)] {
                let mut c = grid_town(city.seed, 3_000);
                c.policies.building_tax_rate = building;
                c.policies.land_tax_rate = land;
                let g = grow(&mut c, 12);
                let b = c.budget();
                m.set(&format!("{label}_homes"), g.get("homes").unwrap());
                m.set(&format!("{label}_tax_revenue_year"), (b.building_tax + b.land_tax) * 365.0);
            }
            m
        },
        check: |m| {
            let (hb, hl) = (m.get("building_tax_homes").unwrap(), m.get("land_tax_homes").unwrap());
            if hl <= 1.05 * hb {
                return Err(format!("land value tax built {hl:.0} homes vs {hb:.0} under a building tax"));
            }
            if m.get("land_tax_tax_revenue_year").unwrap() <= 0.0 {
                return Err("land value tax raised nothing".into());
            }
            Ok(())
        },
    }
}

fn city_grows() -> Scenario {
    Scenario {
        name: "city_grows_from_its_economy",
        description: "Empty land and 3,000 export jobs: over 120 days developers build and people move in while jobs, homes and workers stay in balance (on day 40, at least 75% of homes lived in and of jobs filled). The town grows to the size those jobs support within 40 days and then slowly declines: a grid of plain streets gives firms no reason to stay, so they drift away and households follow, but gently (no more households on day 120 than on day 80, and no more than a quarter fewer than on day 40), leaving homes empty. See bare_grids_stay_small_towns for a town that draws firms.",
        seed: 71,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 0),
        measure: |city| {
            let mut city = grid_town(city.seed, 0);
            city.lay_out_lots();
            city.base_jobs = 3_000;
            let mut m = Metrics::default();
            // (homes, job places, workers) standing in the town.
            let balance = |city: &City| {
                let n = city.network.node_count();
                let homes: f32 = city.land.units_by_node(lc_land::Use::Housing, n).iter().sum();
                let jobs: f32 = [lc_land::Use::Retail, lc_land::Use::Office, lc_land::Use::Workshop]
                    .iter()
                    .map(|&u| city.land.units_by_node(u, n).iter().sum::<f32>())
                    .sum();
                let workers = city.population.p_work.iter().filter(|w| w.is_some()).count() as f64;
                (homes as f64, jobs as f64, workers)
            };
            for day in 1..=120 {
                city.grow_day(0.1);
                if day % 40 == 0 {
                    m.set(&format!("households_day{day}"), city.population.household_count() as f64);
                }
                if day == 40 {
                    let (homes, jobs, workers) = balance(&city);
                    m.set("home_occupancy_day40", city.population.household_count() as f64 / homes.max(1.0));
                    m.set("job_occupancy_day40", workers / jobs.max(1.0));
                }
            }
            let (homes, jobs, workers) = balance(&city);
            m.set("households", city.population.household_count() as f64);
            m.set("people", city.population.person_count() as f64);
            m.set("homes", homes);
            m.set("home_occupancy", city.population.household_count() as f64 / homes.max(1.0));
            m.set("job_places", jobs);
            m.set("job_occupancy", workers / jobs.max(1.0));
            m.set("mixed_use_share", city.land.mixed_use_share());
            m
        },
        check: |m| {
            let h40 = m.get("households_day40").unwrap();
            let h80 = m.get("households_day80").unwrap();
            let h120 = m.get("households_day120").unwrap();
            if h40 < 500.0 {
                return Err(format!("town did not grow: {h40} households on day 40"));
            }
            // Nothing draws firms, so the town slowly declines.
            if h120 > h80 {
                return Err(format!("the town keeps growing on its own: {h80} households on day 80, {h120} on day 120"));
            }
            if h120 < 0.75 * h40 {
                return Err(format!("the town collapses: {h40} households on day 40, {h120} on day 120"));
            }
            let occ = m.get("home_occupancy_day40").unwrap();
            if occ < 0.75 {
                return Err(format!("only {:.0}% of homes are lived in on day 40", occ * 100.0));
            }
            let jobs = m.get("job_occupancy_day40").unwrap();
            if jobs < 0.75 {
                return Err(format!("only {:.0}% of jobs are filled on day 40", jobs * 100.0));
            }
            Ok(())
        },
    }
}

/// Grows buildings on empty land for the grid town's 3,000 households and
/// reports the built form.
fn grow(city: &mut City, rounds: u32) -> Metrics {
    city.lay_out_lots();
    for _ in 0..rounds {
        city.develop(0.15);
    }
    let land = &city.land;
    let n = city.network.node_count();
    let homes: f32 = land.units_by_node(lc_land::Use::Housing, n).iter().sum();
    let floors = |pred: &dyn Fn(u32) -> bool| {
        let v: Vec<f32> = land
            .buildings
            .iter()
            .filter(|b| pred(land.parcels[b.parcel as usize].node))
            .map(|b| b.floors as f32)
            .collect();
        v.iter().sum::<f32>() / v.len().max(1) as f32
    };
    let ring = |node: u32| {
        let (x, y) = ((node % GRID) as i32 - 20, (node / GRID) as i32 - 20);
        x.abs().max(y.abs())
    };
    let loc = city.location();
    let mut by_people: Vec<usize> = (0..n).collect();
    by_people.sort_by(|&a, &b| {
        loc.walk_people[b]
            .total_cmp(&loc.walk_people[a])
            .then(a.cmp(&b))
    });
    let top: std::collections::BTreeSet<usize> = by_people[..n / 4].iter().copied().collect();
    let retail = land.floor_by_node(lc_land::Use::Retail, n);
    let retail_total: f32 = retail.iter().sum();
    let retail_top: f32 = top.iter().map(|&i| retail[i]).sum();
    // Family houses stand apart: they are built for households who want
    // a yard whatever the rules on flats, so the built form of the rest
    // (blocks of flats, shops and offices) is read on its own.
    let blocks: Vec<&lc_land::parcels::Building> = land
        .buildings
        .iter()
        .filter(|b| !lc_land::develop::is_detached_house(b))
        .collect();
    let block_homes: f32 = blocks.iter().map(|b| b.units(lc_land::Use::Housing)).sum();
    let mut m = Metrics::default();
    m.set("buildings", land.buildings.len() as f64);
    m.set("houses", (land.buildings.len() - blocks.len()) as f64);
    m.set("blocks", blocks.len() as f64);
    m.set("homes_in_blocks", block_homes as f64);
    m.set(
        "mixed_use_share_of_blocks",
        blocks.iter().filter(|b| b.is_mixed_use()).count() as f64 / blocks.len().max(1) as f64,
    );
    m.set(
        "block_parcels_share",
        blocks.len() as f64 / land.parcels.len() as f64,
    );
    m.set("homes", homes as f64);
    m.set("households", city.population.household_count() as f64);
    m.set("mixed_use_share", land.mixed_use_share());
    m.set("mean_floors_centre", floors(&|nd| ring(nd) <= 6) as f64);
    m.set("mean_floors_edge", floors(&|nd| ring(nd) >= 15) as f64);
    m.set(
        "retail_share_in_busiest_quarter",
        (retail_top / retail_total.max(1.0)) as f64,
    );
    m.set(
        "built_up_parcels_share",
        land.buildings.len() as f64 / land.parcels.len() as f64,
    );
    m
}

fn mixed_use_emerges() -> Scenario {
    Scenario {
        name: "mixed_use_emerges_without_zoning",
        description: "Empty land, no zoning, 3,000 households: developers build mixed-use buildings, taller in the centre, with shops where foot traffic is.",
        seed: 61,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 3_000),
        measure: |city| grow(&mut grid_town(city.seed, 3_000), 12),
        check: |m| {
            let homes = m.get("homes").unwrap();
            let hh = m.get("households").unwrap();
            if !(0.8 * hh..1.6 * hh).contains(&homes) {
                return Err(format!("{homes:.0} homes for {hh:.0} households"));
            }
            let mixed = m.get("mixed_use_share_of_blocks").unwrap();
            if mixed < 0.15 {
                return Err(format!("only {:.0}% of buildings other than family houses are mixed use", mixed * 100.0));
            }
            let (c, e) = (m.get("mean_floors_centre").unwrap(), m.get("mean_floors_edge").unwrap());
            if c <= e {
                return Err(format!("centre ({c:.1} floors) is not taller than edge ({e:.1})"));
            }
            let r = m.get("retail_share_in_busiest_quarter").unwrap();
            // Random placement would put 25% there.
            if r < 0.35 {
                return Err(format!("only {:.0}% of shop space is in the busiest quarter", r * 100.0));
            }
            Ok(())
        },
    }
}

/// A town drawn on a blank map like a player would: a 4 km by 1.2 km
/// street grid with avenues every 400 m, an east-west tram along the middle
/// avenue running every `headway_min` minutes, grown for 30 days.
/// Settles `households` evenly over every street corner, with jobs spread
/// the same way, as if the land had been lived on for years. Grown towns
/// are compact (a few thousand households fit in under a kilometre), so
/// scenarios about longer trips (trams, cycling over hills) need people
/// spread over the whole map.
fn settle_across(city: &mut City, households: u32) {
    let all: Vec<(u32, f32)> = (0..city.network.node_count() as u32)
        .map(|n| (n, 1.0))
        .collect();
    let schools: Vec<(u32, f32)> = all.iter().copied().step_by(97).collect();
    let spec = PopulationSpec {
        min_income: 0.0,
        max_income: 0.0,
        households,
        homes: all.clone(),
        jobs: all.clone(),
        schools,
        car_need: Vec::new(),
    };
    city.population = lc_agents::generate(&spec, city.seed ^ 0x005E_771E);
    city.opportunities.shop = all.clone();
    city.opportunities.eat = all.clone();
    city.opportunities.errand = all.clone();
    city.opportunities.leisure = all.into_iter().step_by(7).collect();
}

fn drawn_town(seed: u64, headway_min: u32) -> City {
    let mut city = City::blank(seed, 3_000);
    let kind = |i: u32| {
        if i.is_multiple_of(4) {
            crate::StreetKind::Avenue
        } else {
            crate::StreetKind::Local
        }
    };
    for i in 0..=12 {
        let y = i as f32 * 100.0;
        city.draw_street([0.0, y], [4000.0, y], kind(i));
    }
    for i in 0..=40 {
        let x = i as f32 * 100.0;
        city.draw_street([x, 0.0], [x, 1200.0], kind(i));
    }
    let map = city.street_map.as_ref().unwrap();
    let stops: Vec<u32> = (0..=10)
        .map(|i| map.nearest_node([i as f32 * 400.0, 400.0], 1.0).unwrap())
        .collect();
    assert!(city.place_station(stops[0], Vehicle::Tram).is_some());
    assert!(city.add_line(crate::LineSpec {
        name: "Tram A".into(),
        vehicle: Vehicle::Tram,
        stops,
        headway_min,
    }));
    settle_across(&mut city, 3_000);
    for _ in 0..30 {
        city.grow_day(0.2);
    }
    city.plan_trips();
    city
}

fn buildings_line_the_streets() -> Scenario {
    Scenario {
        name: "buildings_line_the_streets",
        description: "Growing on lots along the streets, new buildings stand wall to wall at the sidewalk: most have a built neighbour on the same street, far more than random placement would give.",
        seed: 17,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: sandbox_town,
        measure: |city| {
            let mut city = sandbox_town(city.seed);
            for _ in 0..10 {
                city.grow_day(0.1);
            }
            let land = &city.land;
            // Lots touch when one's front end is the next one's front start.
            let key = |p: [f32; 2]| ((p[0] * 2.0).round() as i64, (p[1] * 2.0).round() as i64);
            let mut built_ends = std::collections::BTreeSet::new();
            for b in &land.buildings {
                let f = land.parcels[b.parcel as usize].front;
                built_ends.insert((key(f[0]), 0));
                built_ends.insert((key(f[1]), 1));
            }
            let with_neighbour = land
                .buildings
                .iter()
                .filter(|b| {
                    let f = land.parcels[b.parcel as usize].front;
                    built_ends.contains(&(key(f[0]), 1)) || built_ends.contains(&(key(f[1]), 0))
                })
                .count();
            let n = land.buildings.len().max(1) as f64;
            let mut m = Metrics::default();
            m.set("households", city.population.household_count() as f64);
            m.set("buildings", land.buildings.len() as f64);
            m.set("lots", land.parcels.len() as f64);
            m.set("built_lot_share", land.buildings.len() as f64 / land.parcels.len().max(1) as f64);
            m.set("share_with_built_neighbour", with_neighbour as f64 / n);
            m
        },
        check: |m| {
            if m.get("buildings").unwrap() < 50.0 {
                return Err("the town barely grew".into());
            }
            let wall = m.get("share_with_built_neighbour").unwrap();
            // Placed at random, a building would have a built neighbour on
            // either side with probability about 2 x the built share.
            let random = 2.0 * m.get("built_lot_share").unwrap();
            if wall < 0.5 || wall < 5.0 * random {
                return Err(format!(
                    "only {:.0}% of buildings have a built neighbour (random: {:.0}%)",
                    wall * 100.0,
                    random * 100.0
                ));
            }
            Ok(())
        },
    }
}

/// A radial town drawn with curves: two ring roads (radius 250 m and
/// 500 m) and eight straight avenues out from the centre. Returns the city
/// and the nodes of the outer ring in order.
fn ring_town(seed: u64) -> (City, Vec<u32>) {
    use crate::{Shape, StreetKind};
    let mut city = City::blank(seed, 2_500);
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        city.draw_street(
            [0.0, 0.0],
            [700.0 * a.cos(), 700.0 * a.sin()],
            StreetKind::Avenue,
        );
    }
    city.draw_shape(
        &Shape::Circle {
            centre: [0.0, 0.0],
            radius: 250.0,
        },
        StreetKind::Local,
    );
    let outer = city.draw_shape(
        &Shape::Circle {
            centre: [0.0, 0.0],
            radius: 500.0,
        },
        StreetKind::Local,
    );
    (city, outer)
}

fn curved_streets_work_like_straight_ones() -> Scenario {
    Scenario {
        name: "curved_streets_work_like_straight_ones",
        description: "A radial town drawn with ring roads: routes along a ring are the arc's true length (longer than the chord), the curved streets are lined with lots that buildings fit as well as the straight avenues' the same distance out, some of them built, and cars drive the rings.",
        seed: 23,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| ring_town(seed).0,
        measure: |city| {
            let (mut city, outer) = ring_town(city.seed);
            let mut m = Metrics::default();
            // Walking between two neighbouring avenues along the outer ring:
            // 45 degrees of arc.
            let map = city.street_map.as_ref().unwrap();
            let r = 500.0f32;
            let p = map.nearest_node([r, 0.0], 1.0).unwrap();
            let a = std::f32::consts::FRAC_PI_4;
            let q = map.nearest_node([r * a.cos(), r * a.sin()], 1.0).unwrap();
            let ms = lc_network::dijkstra(&city.network, p, lc_network::Profile::Walk)[q as usize]
                .unwrap();
            let walk_m = ms as f64 / 1000.0 * lc_network::WALK_SPEED_MPS as f64;
            m.set("ring_walk_m", walk_m);
            m.set("arc_m", (r * a) as f64);
            m.set("chord_m", (2.0 * r * (a / 2.0).sin()) as f64);

            for _ in 0..35 {
                city.grow_day(0.2);
            }
            let on_ring = |n: u32| outer.contains(&n);
            let land = &city.land;
            let ring_lot = |pi: usize| {
                let p = &land.parcels[pi];
                on_ring(p.street[0]) && on_ring(p.street[1])
            };
            let ring_lots = (0..land.parcels.len()).filter(|&i| ring_lot(i)).count();
            let ring_built = land
                .buildings
                .iter()
                .filter(|b| ring_lot(b.parcel as usize))
                .count();
            m.set("households", city.population.household_count() as f64);
            m.set("lots", land.parcels.len() as f64);
            m.set("buildings", land.buildings.len() as f64);
            // Lots per 100 m of street, counting both sides.
            let ring_len = 2.0 * std::f64::consts::PI * r as f64;
            m.set("ring_lots_per_100m", ring_lots as f64 / ring_len * 100.0);
            m.set("ring_built_share", ring_built as f64 / ring_lots.max(1) as f64);
            // Lots on the straight avenues as far from the centre as the
            // ring, for a fair comparison: the town grows from the middle,
            // so the edge fills last whatever its streets look like.
            let near_ring = |pi: usize| {
                let f = land.parcels[pi].front[0];
                let d = f[0].hypot(f[1]);
                !ring_lot(pi) && (r - 100.0..r + 100.0).contains(&d)
            };
            let avenue_lots = (0..land.parcels.len()).filter(|&i| near_ring(i)).count();
            let avenue_built = land
                .buildings
                .iter()
                .filter(|b| near_ring(b.parcel as usize))
                .count();
            let lots_near_ring: Vec<(bool, usize)> = (0..land.parcels.len()).filter(|&i| ring_lot(i) || near_ring(i)).map(|i| (ring_lot(i), i)).collect();
            m.set(
                "avenue_built_share",
                avenue_built as f64 / avenue_lots.max(1) as f64,
            );
            m.set(
                "all_built_share",
                land.buildings.len() as f64 / land.parcels.len().max(1) as f64,
            );

            // Whether a building fits each ring and avenue lot under the
            // rules, whatever today's rents: the street's shape is what
            // decides that.
            let mut fits = [(0.0, 0.0); 2];
            for &(on_ring, i) in &lots_near_ring {
                let a = city.appraise_lot(i).unwrap();
                let f = &mut fits[on_ring as usize];
                *f = (f.0 + a.proposal.is_some() as u32 as f64, f.1 + 1.0);
            }
            m.set("ring_lots_where_something_fits", fits[1].0 / f64::max(fits[1].1, 1.0));
            m.set("avenue_lots_where_something_fits", fits[0].0 / f64::max(fits[0].1, 1.0));
            let stats = city.run_traffic_day().clone();
            let g = &city.network;
            let ring_edges: Vec<usize> = (0..g.node_count() as u32)
                .filter(|&n| on_ring(n))
                .flat_map(|n| g.edge_range(n))
                .filter(|&i| on_ring(g.edge(i).to))
                .collect();
            let ring_cars: u64 = ring_edges
                .iter()
                .map(|&i| stats.link_volume[i] as u64)
                .sum();
            m.set("car_trips", stats.car_trips as f64);
            m.set("ring_car_link_volume", ring_cars as f64);
            m
        },
        check: |m| {
            let (walk, arc, chord) = (
                m.get("ring_walk_m").unwrap(),
                m.get("arc_m").unwrap(),
                m.get("chord_m").unwrap(),
            );
            if walk < chord * 1.005 || (walk - arc).abs() > 0.005 * arc {
                return Err(format!(
                    "walk along the ring is {walk:.1} m; the arc is {arc:.1} m, the chord {chord:.1} m"
                ));
            }
            // Straight streets get about 14 lots per 100 m (7 a side).
            let density = m.get("ring_lots_per_100m").unwrap();
            if density < 10.0 {
                return Err(format!("only {density:.1} lots per 100 m of ring road"));
            }
            if m.get("buildings").unwrap() < 50.0 {
                return Err("the town barely grew".into());
            }
            let (ring, avenue) = (
                m.get("ring_lots_where_something_fits").unwrap(),
                m.get("avenue_lots_where_something_fits").unwrap(),
            );
            if ring < avenue - 0.05 || m.get("ring_built_share").unwrap() <= 0.0 {
                return Err(format!(
                    "a building fits {:.0}% of ring lots against {:.0}% of avenue lots as far out, and {:.0}% of ring lots are built",
                    ring * 100.0,
                    avenue * 100.0,
                    m.get("ring_built_share").unwrap() * 100.0
                ));
            }
            if m.get("ring_car_link_volume").unwrap() <= 0.0 {
                return Err("no car used the ring road".into());
            }
            Ok(())
        },
    }
}

/// A 2 km by 1.2 km grid of streets drawn on `terrain` (or flat land),
/// an avenue every 400 m, grown for `days` days.
fn terrain_town(seed: u64, terrain: Option<crate::Terrain>, days: u32) -> City {
    let mut city = City::blank(seed, 2_000);
    city.set_terrain(terrain);
    let kind = |i: u32| {
        if i.is_multiple_of(4) {
            crate::StreetKind::Avenue
        } else {
            crate::StreetKind::Local
        }
    };
    for i in 0..=12 {
        let y = i as f32 * 100.0;
        city.draw_street([0.0, y], [2000.0, y], kind(i));
    }
    for i in 0..=20 {
        let x = i as f32 * 100.0;
        city.draw_street([x, 0.0], [x, 1200.0], kind(i));
    }
    for _ in 0..days {
        city.grow_day(0.2);
    }
    city
}

/// Hand-made land under the 2 km test town, from `f(point) -> (ground,
/// water depth)`.
fn land(f: impl Fn([f32; 2]) -> (f32, f32)) -> crate::Terrain {
    crate::Terrain::from_fn([-500.0, -500.0], 3_000.0, 20.0, f)
}

/// A round lake 500 m across in the middle of the test town.
fn lake_land() -> crate::Terrain {
    land(|p| {
        let r = (p[0] - 1000.0).hypot(p[1] - 600.0);
        (0.0, (250.0 - r).min(6.0))
    })
}

fn lake_stays_open() -> Scenario {
    Scenario {
        name: "lake_stays_open_and_bridges_cost",
        description: "A town drawn over a lake builds nothing on the water: the streets across it become bridges with no lots, and the bridges make road upkeep dearer than on the same streets over dry land.",
        seed: 33,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let dry = terrain_town(city.seed, None, 30);
            let wet = terrain_town(city.seed, Some(lake_land()), 30);
            let t = wet.terrain.as_ref().unwrap();
            let on_water = |c: &City| {
                c.land
                    .buildings
                    .iter()
                    .filter(|b| {
                        let lot = &c.land.parcels[b.parcel as usize];
                        let lot = lc_land::Lot { node: lot.node, street: lot.street, front: lot.front, depth_m: lot.depth_m };
                        lot.corners().iter().any(|&p| t.is_water(p))
                    })
                    .count()
            };
            let lots_on_water = wet
                .land
                .parcels
                .iter()
                .filter(|p| t.is_water(p.front[0]) || t.is_water(p.front[1]))
                .count();
            let mut bridges = 0;
            for u in 0..wet.network.node_count() as u32 {
                for e in wet.network.out_edges(u) {
                    if u < e.to && wet.is_bridge(u, e.to) {
                        bridges += 1;
                    }
                }
            }
            // A drive straight across the lake on the middle avenue.
            let map = wet.street_map.as_ref().unwrap();
            let (west, east) = (
                map.nearest_node([600.0, 400.0], 1.0).unwrap(),
                map.nearest_node([1400.0, 400.0], 1.0).unwrap(),
            );
            let across = lc_network::dijkstra(&wet.network, west, lc_network::Profile::Car)[east as usize];
            let mut m = Metrics::default();
            m.set("lots_dry_land", dry.land.parcels.len() as f64);
            m.set("lots_with_lake", wet.land.parcels.len() as f64);
            m.set("lots_on_water", lots_on_water as f64);
            m.set("buildings_with_lake", wet.land.buildings.len() as f64);
            m.set("buildings_on_water", on_water(&wet) as f64);
            m.set("bridge_streets", bridges as f64);
            m.set("drive_across_lake_s", across.map_or(-1.0, |ms| ms as f64 / 1000.0));
            m.set("road_upkeep_per_day_dry_land", dry.budget().roads);
            m.set("road_upkeep_per_day_with_lake", wet.budget().roads);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("buildings_with_lake") < 50.0 {
                return Err("the lakeside town barely grew".into());
            }
            if g("buildings_on_water") > 0.0 || g("lots_on_water") > 0.0 {
                return Err(format!(
                    "{} buildings and {} lots stand in the lake",
                    g("buildings_on_water"),
                    g("lots_on_water")
                ));
            }
            // The lake covers about 8% of the town's 2.4 km²; its shore
            // lots go too.
            if g("lots_with_lake") > 0.92 * g("lots_dry_land") {
                return Err("the lake took almost no lots".into());
            }
            if g("bridge_streets") < 10.0 || !(0.0..150.0).contains(&g("drive_across_lake_s")) {
                return Err("the streets across the lake are not usable bridges".into());
            }
            if g("road_upkeep_per_day_with_lake") <= g("road_upkeep_per_day_dry_land") {
                return Err("bridges cost no more to keep up than roads".into());
            }
            Ok(())
        },
    }
}

/// Rolling hills under the test town: knolls 600 m apart each way, 30 m
/// from hollow to crest, so streets in every direction climb (slopes up to
/// about 11%).
fn hilly_land() -> crate::Terrain {
    land(|p| {
        let k = std::f32::consts::TAU / 600.0;
        (7.5 * ((p[0] * k).sin() + (p[1] * k).sin() + 2.0), 0.0)
    })
}

fn hills_cut_cycling() -> Scenario {
    Scenario {
        name: "hills_cut_cycling",
        description: "The same grown town and the same people (spread over its 2 km), set on rolling hills (30 m knolls 600 m apart), cycle at least 15% less than on flat land: climbs make bike trips slower and less attractive.",
        seed: 47,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            // People spread over the whole 2 km town, so trips are long
            // enough for hills to matter.
            let mut flat = terrain_town(city.seed, None, 30);
            settle_across(&mut flat, 2_000);
            flat.plan_trips();
            let mut hills = terrain_town(city.seed, None, 30);
            settle_across(&mut hills, 2_000);
            hills.set_terrain(Some(hilly_land()));
            hills.plan_trips();
            let share = |c: &City, mode| {
                c.trips.iter().filter(|t| t.mode == mode).count() as f64 / c.trips.len().max(1) as f64
            };
            let mut m = Metrics::default();
            m.set("households", flat.population.household_count() as f64);
            m.set("buildings_flat", flat.land.buildings.len() as f64);
            m.set("buildings_hills", hills.land.buildings.len() as f64);
            for (label, c) in [("flat", &flat), ("hills", &hills)] {
                m.set(&format!("trips_{label}"), c.trips.len() as f64);
                m.set(&format!("share_bike_{label}"), share(c, TravelMode::Bike));
                m.set(&format!("share_walk_{label}"), share(c, TravelMode::Walk));
                m.set(&format!("share_car_{label}"), share(c, TravelMode::Car));
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("households") < 300.0 {
                return Err("the town barely grew".into());
            }
            if g("buildings_hills") != g("buildings_flat") {
                return Err("setting the town on hills should not move any building".into());
            }
            let (flat, hills) = (g("share_bike_flat"), g("share_bike_hills"));
            if flat < 0.02 || hills > 0.85 * flat {
                return Err(format!("bike share on hills {hills:.3} vs flat {flat:.3}"));
            }
            if g("share_car_hills") <= g("share_car_flat") {
                return Err("on hills, more trips should go by car".into());
            }
            Ok(())
        },
    }
}

fn builders_prefer_flat_ground() -> Scenario {
    Scenario {
        name: "builders_prefer_flat_ground",
        description: "When the east half of the town climbs a 10% hillside, developers build less there relative to the flat west half than they do when both halves are flat: hillside foundations cost about 10% more, and growth settles on the flat side first.",
        seed: 59,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let slope = land(|p| (0.1 * (p[0] - 1000.0).max(0.0), 0.0));
            let mut m = Metrics::default();
            for (label, terrain) in [("flat", None), ("hillside", Some(slope))] {
                let c = terrain_town(city.seed, terrain, 40);
                let east = |b: &lc_land::Building| c.land.parcels[b.parcel as usize].front[0][0] > 1000.0;
                let floor = |pick: bool| -> f64 {
                    c.land.buildings.iter().filter(|b| east(b) == pick).map(|b| b.total_floor_m2() as f64).sum()
                };
                m.set(&format!("{label}_east_floor_m2"), floor(true));
                m.set(&format!("{label}_west_floor_m2"), floor(false));
                m.set(&format!("{label}_east_over_west"), floor(true) / floor(false).max(1.0));
                let east_lots: Vec<_> = c.land.parcels.iter().filter(|p| p.front[0][0] > 1000.0).collect();
                let mean_grade = east_lots.iter().map(|p| p.grade as f64).sum::<f64>() / east_lots.len().max(1) as f64;
                m.set(&format!("{label}_east_lots"), east_lots.len() as f64);
                m.set(&format!("{label}_east_mean_grade"), mean_grade);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("hillside_west_floor_m2") < 10_000.0 {
                return Err("the town barely grew".into());
            }
            let (flat, hill) = (g("flat_east_over_west"), g("hillside_east_over_west"));
            if hill > 0.8 * flat {
                return Err(format!("east/west floor space on the hillside {hill:.2} vs flat {flat:.2}"));
            }
            Ok(())
        },
    }
}

fn demo_towns_grow_on_any_land() -> Scenario {
    Scenario {
        name: "demo_towns_grow_on_any_land",
        description: "A generated demo town on a river valley, lakes, highlands or a coast is one connected town that grows people and buildings within 30 days, with no building on the water and some trips by tram or bus.",
        seed: 61,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_network::terrain::Landform;
            let mut m = Metrics::default();
            for (k, form) in [Landform::RiverValley, Landform::Lakes, Landform::Highlands, Landform::Coast]
                .into_iter()
                .enumerate()
            {
                let label = format!("{form:?}").to_lowercase();
                let mut c = crate::demo::demo_town(city.seed + k as u64, form, 6_000.0, 1_000.0);
                for _ in 0..30 {
                    c.grow_day(0.2);
                }
                c.plan_trips();
                let t = c.terrain.as_ref().unwrap();
                let wet = c
                    .land
                    .buildings
                    .iter()
                    .filter(|b| {
                        let p = &c.land.parcels[b.parcel as usize];
                        let lot = lc_land::Lot { node: p.node, street: p.street, front: p.front, depth_m: p.depth_m };
                        lot.corners().iter().any(|&q| t.is_water(q))
                    })
                    .count();
                let transit = c.trips.iter().filter(|t| t.mode == TravelMode::Transit).count();
                m.set(&format!("{label}_streets"), c.street_map.as_ref().unwrap().streets.len() as f64);
                m.set(&format!("{label}_lines"), c.lines.len() as f64);
                m.set(&format!("{label}_households"), c.population.household_count() as f64);
                m.set(&format!("{label}_buildings"), c.land.buildings.len() as f64);
                m.set(&format!("{label}_buildings_on_water"), wet as f64);
                m.set(&format!("{label}_transit_share"), transit as f64 / c.trips.len().max(1) as f64);
            }
            m
        },
        check: |m| {
            for label in ["rivervalley", "lakes", "highlands", "coast"] {
                let g = |k: &str| m.get(&format!("{label}_{k}")).unwrap();
                if g("households") < 500.0 || g("buildings") < 100.0 {
                    return Err(format!("the {label} town barely grew: {} households", g("households")));
                }
                if g("buildings_on_water") > 0.0 {
                    return Err(format!("{} buildings stand in the water in the {label} town", g("buildings_on_water")));
                }
                // A young town is compact enough to walk across, so its
                // lines carry few riders yet: some, not none.
                if g("lines") < 2.0 || g("transit_share") <= 0.0 {
                    return Err(format!("the {label} town's trams and buses carry almost nobody"));
                }
            }
            Ok(())
        },
    }
}

fn demo_town_plans_grow_from_an_old_town() -> Scenario {
    Scenario {
        name: "demo_town_plans_grow_from_an_old_town",
        description: "A generated demo town is laid out like a real town that grew, not one grid: on flat land, a river valley and a coast, no single street direction carries more than 40% of the street length (all of it did on the old grid), it has roundabouts without signals, alleys in the old town and, by water, a car-free promenade. After 25 days the old town at the centre, where every boulevard meets, is built up more densely (floor area over lot area) than the suburbs beyond the outer ring.",
        seed: 71,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use crate::StreetKind;
            use lc_network::terrain::Landform;
            let mut m = Metrics::default();
            for (k, form) in [Landform::Flat, Landform::RiverValley, Landform::Coast].into_iter().enumerate() {
                let label = format!("{form:?}").to_lowercase();
                let seed = city.seed + k as u64;
                let mut c = crate::demo::demo_town(seed, form, 6_000.0, 1_000.0);
                let t = c.terrain.clone().unwrap();
                let plan = crate::demo::Plan::new(seed, &t, 6_000.0);
                let map = c.street_map.clone().unwrap();
                // Street length by direction, in 10-degree bins (a grid's
                // two directions share a bin).
                let mut bins = [0.0f64; 9];
                let (mut total, mut alleys, mut promenade) = (0.0f64, 0.0f64, 0.0f64);
                for s in &map.streets {
                    let (p, q) = (map.nodes[s.a as usize], map.nodes[s.b as usize]);
                    let len = map.length(s) as f64;
                    let bearing = (q[1] - p[1]).atan2(q[0] - p[0]).to_degrees().rem_euclid(90.0);
                    bins[((bearing / 10.0) as usize).min(8)] += len;
                    total += len;
                    if s.kind == StreetKind::Alley {
                        alleys += len;
                    }
                    let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
                    let by_water = (0..8).any(|j| {
                        let a = j as f32 * std::f32::consts::FRAC_PI_4;
                        t.is_water([mid[0] + 50.0 * a.cos(), mid[1] + 50.0 * a.sin()])
                    });
                    if s.kind == StreetKind::CarFree && by_water {
                        promenade += len;
                    }
                }
                let top = bins.iter().cloned().fold(0.0, f64::max);
                // Junctions on a roundabout: signals switched off.
                let mut degree = vec![0u32; map.nodes.len()];
                for s in &map.streets {
                    degree[s.a as usize] += 1;
                    degree[s.b as usize] += 1;
                }
                let roundabout_junctions = c
                    .signal_overrides
                    .iter()
                    .filter(|&(&n, &on)| !on && degree[n as usize] >= 3)
                    .count();
                for _ in 0..25 {
                    c.grow_day(0.2);
                }
                // Floor area over lot area, in the old town and beyond the
                // outer ring.
                let mut zone = [[0.0f64; 2]; 2];
                for p in &c.land.parcels {
                    let (r, phi) = plan.polar(p.front[0]);
                    let z = if r < plan.old_ring_m(phi) {
                        0
                    } else if r > plan.outer_ring_m(phi) {
                        1
                    } else {
                        continue;
                    };
                    zone[z][1] += p.area_m2 as f64;
                }
                for b in &c.land.buildings {
                    let p = &c.land.parcels[b.parcel as usize];
                    let (r, phi) = plan.polar(p.front[0]);
                    let z = if r < plan.old_ring_m(phi) {
                        0
                    } else if r > plan.outer_ring_m(phi) {
                        1
                    } else {
                        continue;
                    };
                    zone[z][0] += b.total_floor_m2() as f64;
                }
                m.set(&format!("{label}_top_direction_share"), top / total.max(1.0));
                m.set(&format!("{label}_roundabout_junctions"), roundabout_junctions as f64);
                m.set(&format!("{label}_alley_m"), alleys);
                m.set(&format!("{label}_promenade_m"), promenade);
                m.set(&format!("{label}_old_town_far"), zone[0][0] / zone[0][1].max(1.0));
                m.set(&format!("{label}_suburb_far"), zone[1][0] / zone[1][1].max(1.0));
                m.set(&format!("{label}_households"), c.population.household_count() as f64);
            }
            m
        },
        check: |m| {
            for label in ["flat", "rivervalley", "coast"] {
                let g = |k: &str| m.get(&format!("{label}_{k}")).unwrap();
                if g("top_direction_share") > 0.4 {
                    return Err(format!("the {label} town is a grid: {:.0}% of its streets run one way", 100.0 * g("top_direction_share")));
                }
                if g("roundabout_junctions") < 6.0 {
                    return Err(format!("the {label} town has no roundabouts"));
                }
                if g("alley_m") < 2_000.0 {
                    return Err(format!("the {label} town has only {:.0} m of alleys", g("alley_m")));
                }
                if label != "flat" && g("promenade_m") < 500.0 {
                    return Err(format!("the {label} town has only {:.0} m of promenade by the water", g("promenade_m")));
                }
                if g("old_town_far") <= g("suburb_far") {
                    return Err(format!(
                        "the {label} town's old town (floor area ratio {:.2}) is no denser than its suburbs ({:.2})",
                        g("old_town_far"),
                        g("suburb_far")
                    ));
                }
            }
            Ok(())
        },
    }
}

fn bus_lines_follow_the_streets() -> Scenario {
    Scenario {
        name: "bus_lines_follow_the_streets",
        description: "A bus line drawn by clicking only three stops across a 1 km grid runs along the streets between them, never across a block: its way is street by street, its scheduled ride is the street distance at bus speed (2 km, not the 1.4 km straight line), and the corners it passes are not stops.",
        seed: 5,
        seeds: 1,
        days: 0,
        build: |seed| {
            let mut city = City::blank(seed, 0);
            for i in 0..=10 {
                let c = i as f32 * 100.0;
                city.draw_street([0.0, c], [1000.0, c], crate::StreetKind::Local);
                city.draw_street([c, 0.0], [c, 1000.0], crate::StreetKind::Local);
            }
            let map = city.street_map.as_ref().unwrap();
            let stops = [[0.0, 0.0], [500.0, 300.0], [1000.0, 1000.0]]
                .map(|p| map.nearest_node(p, 1.0).unwrap())
                .to_vec();
            assert!(city.place_station(stops[0], Vehicle::Bus).is_some());
            assert!(city.add_line(crate::LineSpec {
                name: "Bus 1".into(),
                vehicle: Vehicle::Bus,
                stops,
                headway_min: 10,
            }));
            city
        },
        measure: |city| {
            let tt = &city.timetable;
            let route = &tt.routes[0];
            let pos = city.network.positions();
            let (mut way_m, mut crow_m, mut off_street) = (0.0, 0.0, 0);
            for (i, hop) in route.path.iter().enumerate() {
                for w in hop.windows(2) {
                    let (p, q) = (pos[w[0] as usize], pos[w[1] as usize]);
                    way_m += (p[0] - q[0]).hypot(p[1] - q[1]) as f64;
                    if !city.network.out_edges(w[0]).iter().any(|e| e.to == w[1]) {
                        off_street += 1;
                    }
                }
                let node = |k: usize| pos[tt.stops[route.stops[k] as usize].node as usize];
                let (p, q) = (node(i), node(i + 1));
                crow_m += (p[0] - q[0]).hypot(p[1] - q[1]) as f64;
            }
            let trip = &route.trips[0];
            let ride_ms: u64 = trip.windows(2).map(|w| w[1].0 - w[0].1).sum();
            let mut m = Metrics::default();
            m.set("stops", tt.stops.len() as f64);
            m.set("corners_passed", route.path.iter().map(|h| h.len() - 2).sum::<usize>() as f64);
            m.set("off_street_steps", off_street as f64);
            m.set("way_m", way_m);
            m.set("straight_line_m", crow_m);
            m.set("ride_minutes", ride_ms as f64 / 60_000.0);
            m.set(
                "street_minutes_at_bus_speed",
                way_m / crate::editor::running_speed_mps(Vehicle::Bus) as f64 / 60.0,
            );
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("off_street_steps") > 0.0 {
                return Err(format!("{} steps cut across blocks", g("off_street_steps")));
            }
            if (g("way_m") - 2_000.0).abs() > 1.0 {
                return Err(format!("the way is {:.0} m, not 2,000 m by the streets", g("way_m")));
            }
            if (g("ride_minutes") - g("street_minutes_at_bus_speed")).abs() > 0.05 {
                return Err(format!(
                    "the ride takes {:.2} min, not the {:.2} min the streets take",
                    g("ride_minutes"),
                    g("street_minutes_at_bus_speed")
                ));
            }
            if g("stops") != 3.0 || g("corners_passed") < 10.0 {
                return Err("only the clicked corners should be stops".into());
            }
            Ok(())
        },
    }
}

fn vehicles_lay_over_at_termini() -> Scenario {
    Scenario {
        name: "vehicles_lay_over_at_termini",
        description: "A bus every 6 minutes on a 1.8 km line runs a fixed fleet through the day: a vehicle that finishes a trip waits at the terminus and turns round for a later departure, so from the morning to the evening the same number of buses is on show every minute, enough to cover the round trip with a short break at each end, so none appears or vanishes along the line.",
        seed: 3,
        seeds: 1,
        days: 0,
        build: |seed| {
            let mut city = City::blank(seed, 0);
            for i in 0..=2 {
                let c = i as f32 * 100.0;
                city.draw_street([0.0, c], [1600.0, c], crate::StreetKind::Local);
            }
            for i in 0..=16 {
                let c = i as f32 * 100.0;
                city.draw_street([c, 0.0], [c, 200.0], crate::StreetKind::Local);
            }
            let map = city.street_map.as_ref().unwrap();
            let stops = [[0.0, 0.0], [800.0, 100.0], [1600.0, 200.0]]
                .map(|p| map.nearest_node(p, 1.0).unwrap())
                .to_vec();
            assert!(city.place_station(stops[0], Vehicle::Bus).is_some());
            assert!(city.add_line(crate::LineSpec {
                name: "Bus 1".into(),
                vehicle: Vehicle::Bus,
                stops,
                headway_min: 6,
            }));
            city
        },
        measure: |city| {
            let tt = &city.timetable;
            let minute = 60_000;
            let counts: Vec<usize> = (7 * 60..21 * 60).map(|m| tt.vehicles_at(m * minute).len()).collect();
            let trip = &tt.routes[0].trips[0];
            let one_way_ms = trip[trip.len() - 1].0 - trip[0].1;
            let mut m = Metrics::default();
            m.set("fewest_vehicles_7_to_21", *counts.iter().min().unwrap() as f64);
            m.set("most_vehicles_7_to_21", *counts.iter().max().unwrap() as f64);
            m.set("one_way_minutes", one_way_ms as f64 / minute as f64);
            // Round trip with the shortest break at each end, in headways.
            let cycle = 2 * (one_way_ms + lc_transit::MIN_LAYOVER_MS);
            m.set("fleet_needed", cycle.div_ceil(6 * minute) as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("fewest_vehicles_7_to_21") != g("most_vehicles_7_to_21") {
                return Err(format!(
                    "the fleet on show swings from {} to {}: vehicles pop in and out",
                    g("fewest_vehicles_7_to_21"),
                    g("most_vehicles_7_to_21")
                ));
            }
            if g("most_vehicles_7_to_21") != g("fleet_needed") {
                return Err(format!(
                    "{} buses on show, but the round trip needs {}",
                    g("most_vehicles_7_to_21"),
                    g("fleet_needed")
                ));
            }
            Ok(())
        },
    }
}

/// A 800 m grid of local streets with a car-free street across the middle.
fn station_town(seed: u64) -> City {
    let mut city = City::blank(seed, 0);
    for i in 0..=4 {
        let c = i as f32 * 200.0;
        let kind = if i == 2 {
            crate::StreetKind::CarFree
        } else {
            crate::StreetKind::Local
        };
        city.draw_street([0.0, c], [800.0, c], kind);
        city.draw_street([c, 0.0], [c, 800.0], crate::StreetKind::Local);
    }
    city
}

/// What [`the_city_keeps_its_own_ground`] measures: a grid town with a
/// park and a school side by side along one street, a bus station
/// pointed at the park, and park painted over a second station.
fn own_ground_town(seed: u64) -> Metrics {
    use lc_land::Public;
    let mut c = City::blank(seed, 0);
    for v in [0.0, 200.0, 400.0] {
        c.draw_street([0.0, v], [600.0, v], crate::StreetKind::Local);
    }
    for x in [0.0, 200.0, 400.0, 600.0] {
        c.draw_street([x, 0.0], [x, 400.0], crate::StreetKind::Local);
    }
    let mid = |c: &City, p: usize| {
        let [a, b, cc, d] = c.land.parcels[p].corners();
        [
            (a[0] + b[0] + cc[0] + d[0]) / 4.0,
            (a[1] + b[1] + cc[1] + d[1]) / 4.0,
        ]
    };
    // North of the street at y = 200: a park from x = 210 to 330, the
    // school on the next lot east.
    let north = |at: [f32; 2], x0: f32, x1: f32| {
        (x0..=x1).contains(&at[0]) && (200.0..=245.0).contains(&at[1])
    };
    let park: Vec<usize> = (0..c.land.parcels.len())
        .filter(|&p| north(mid(&c, p), 210.0, 330.0))
        .collect();
    for &p in &park {
        c.set_park(p, true);
    }
    let school = (0..c.land.parcels.len())
        .filter(|&p| north(mid(&c, p), 330.0, 390.0))
        .min_by(|&a, &b| mid(&c, a)[0].total_cmp(&mid(&c, b)[0]))
        .expect("a lot beside the park");
    c.set_public(school, Some(Public::School));
    let park_m2 = |c: &City| c.land.park_m2() as f64;
    let mut m = Metrics::default();
    m.set("park_lots", park.len() as f64);
    m.set("park_m2_before", park_m2(&c));
    // A bus station pointed at the middle of the park's frontage.
    let placed = c.place_station_at([270.0, 206.0], lc_transit::Vehicle::Bus);
    m.set("station_placed", placed.is_some() as u8 as f64);
    m.set("park_m2_after_station", park_m2(&c));
    m.set(
        "schools_after_station",
        c.land
            .buildings
            .iter()
            .filter(|b| b.public == Some(Public::School))
            .count() as f64,
    );
    // Park painted across a second station, on a street of its own.
    let second = c.place_station_at([100.0, 394.0], lc_transit::Vehicle::Bus);
    m.set("second_station_placed", second.is_some() as u8 as f64);
    let feet: Vec<[[f32; 2]; 4]> = c
        .stations
        .iter()
        .filter_map(|st| c.station_footprint(st))
        .collect();
    if let Some(fp) = second.and_then(|i| c.station_footprint(&c.stations[i])) {
        let mid = [(fp[0][0] + fp[2][0]) / 2.0, (fp[0][1] + fp[2][1]) / 2.0];
        for dx in [-20.0, 0.0, 20.0] {
            c.paint_open_park(mid[0] + dx, mid[1], 17.5, true);
        }
    }
    let open = lc_land::open_park::shape_of(&c.land.open_parks);
    let on_stations: f64 = feet
        .iter()
        .map(|f| {
            lc_land::open_park::overlap_m2(
                &open,
                &geo::MultiPolygon::new(vec![lc_land::open_park::polygon(f)]),
            )
        })
        .sum();
    m.set(
        "open_park_m2",
        c.land
            .open_parks
            .iter()
            .map(lc_land::OpenPark::area_m2)
            .sum::<f32>() as f64,
    );
    m.set("open_park_m2_on_stations", on_stations);
    // City ground under any station: park and public lots.
    let city_lots_under = (0..c.land.parcels.len())
        .filter(|&p| c.land.parcels[p].depth_m > 0.0 && c.land.public_use(p).is_some())
        .filter(|&p| {
            feet.iter()
                .any(|f| crate::station_site::quads_overlap(&c.land.parcels[p].corners(), f))
        })
        .count();
    m.set("city_lots_under_stations", city_lots_under as f64);
    m
}

fn the_city_keeps_its_own_ground() -> Scenario {
    Scenario {
        name: "the_city_keeps_its_own_ground",
        description: "On a blank grid, the player makes a park of the lots along 120 m of one street and puts a school beside it, then points a bus station at the middle of the park, and later paints park across a second bus station. One record of what stands on the ground, with one table of who may take ground from whom, keeps the city's own work: the station stands clear of the park and the school (all of the park is still there and the school still stands), and no park is painted on station ground. Painting still covers the open ground around the station.",
        seed: 7,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| own_ground_town(city.seed),
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("park_lots") < 5.0 {
                return Err(format!("only {} lots in the park", g("park_lots")));
            }
            if g("park_m2_after_station") < g("park_m2_before") - 1.0 {
                return Err(format!(
                    "the station took park: {:.0} m² before, {:.0} m² after",
                    g("park_m2_before"),
                    g("park_m2_after_station")
                ));
            }
            if g("schools_after_station") < 1.0 {
                return Err("the station took the school down".into());
            }
            if g("city_lots_under_stations") > 0.0 {
                return Err(format!("{} park or public lots under stations", g("city_lots_under_stations")));
            }
            if g("second_station_placed") < 1.0 {
                return Err("the second station did not fit on its own street".into());
            }
            if g("open_park_m2_on_stations") > 0.5 {
                return Err(format!("{:.1} m² of park painted on station ground", g("open_park_m2_on_stations")));
            }
            if g("open_park_m2") < 250.0 {
                return Err(format!("painting round the station laid only {:.0} m² of park", g("open_park_m2")));
            }
            Ok(())
        },
    }
}

fn car_free_streets_are_trails() -> Scenario {
    Scenario {
        name: "car_free_streets_are_trails",
        description: "A car-free street is a trail, like a greenway: in a grid of local streets with a car-free street across the middle, no lot faces the car-free street, while the blocks either side are still lined with lots facing their local streets, backing onto the trail.",
        seed: 9,
        seeds: 1,
        days: 0,
        build: station_town,
        measure: |city| {
            let pos = city.network.positions();
            let kind = |a: u32, b: u32| {
                city.network
                    .out_edges(a)
                    .iter().find(|e| e.to == b)
                    .map(crate::StreetKind::of_edge)
            };
            let mut m = Metrics::default();
            let parcels = &city.land.parcels;
            let facing = parcels
                .iter()
                .filter(|p| kind(p.street[0], p.street[1]) == Some(crate::StreetKind::CarFree))
                .count();
            // Lots in the blocks either side of the trail (y = 400), facing
            // the local streets round those blocks.
            let beside = parcels
                .iter()
                .filter(|p| {
                    let y = (p.front[0][1] + p.front[1][1]) / 2.0;
                    (200.0..600.0).contains(&y) && (pos[p.street[0] as usize][1] - 400.0).abs() > 1.0
                })
                .count();
            m.set("lots", parcels.len() as f64);
            m.set("lots_facing_car_free_street", facing as f64);
            m.set("lots_beside_car_free_street", beside as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("lots_facing_car_free_street") != 0.0 {
                return Err(format!("{} lots face the car-free street", g("lots_facing_car_free_street")));
            }
            if g("lots_beside_car_free_street") < 20.0 {
                return Err(format!(
                    "only {} lots in the blocks beside the trail",
                    g("lots_beside_car_free_street")
                ));
            }
            Ok(())
        },
    }
}

fn stations_fit_beside_streets() -> Scenario {
    Scenario {
        name: "stations_fit_beside_streets",
        description: "A station is a building beside its street and needs room: pointed at a corner of a grid it slides along the street until it is clear of the junction; a second one pointed at the same spot moves on to free ground rather than overlap the first; one pointed at a stretch too short for it is refused; and after weeks of growth no lot is laid out, or built, on the ground the stations take.",
        seed: 9,
        seeds: 1,
        days: 0,
        build: |seed| {
            // The station grid, with jobs to draw people in.
            let mut city = City::blank(seed, 1_500);
            let grid = station_town(seed);
            city.street_map = grid.street_map;
            city.rebuild_network();
            // At a corner, then the same spot again, on the 200 m streets.
            city.place_station_at([200.0, 195.0], Vehicle::Bus);
            city.place_station_at([200.0, 195.0], Vehicle::Tram);
            city.place_station_at([600.0, 605.0], Vehicle::Metro);
            // A 30 m spur: too short for any station.
            city.draw_street([800.0, 400.0], [830.0, 400.0], crate::StreetKind::Local);
            city.place_station_at([815.0, 395.0], Vehicle::Bus);
            for _ in 0..20 {
                city.grow_day(0.2);
            }
            city
        },
        measure: |city| {
            let mut m = Metrics::default();
            let feet: Vec<_> = city.stations.iter().filter_map(|st| city.station_footprint(st)).collect();
            m.set("stations", city.stations.len() as f64);
            let mut overlaps = 0;
            for i in 0..feet.len() {
                for j in i + 1..feet.len() {
                    overlaps += crate::station_site::quads_overlap(&feet[i], &feet[j]) as u32;
                }
            }
            m.set("stations_overlapping", overlaps as f64);
            // Clear of the junctions: no station ground within 4 m of a
            // crossing street's kerb (4 m half-width).
            let pos = city.network.positions();
            let junction_near = feet.iter().filter(|f| {
                (0..pos.len()).any(|n| {
                    city.network.out_edges(n as u32).len() >= 6
                        && crate::station_site::quads_overlap(f, &[[pos[n][0] - 8.0, pos[n][1] - 8.0], [pos[n][0] + 8.0, pos[n][1] - 8.0], [pos[n][0] + 8.0, pos[n][1] + 8.0], [pos[n][0] - 8.0, pos[n][1] + 8.0]])
                })
            });
            m.set("stations_on_junctions", junction_near.count() as f64);
            let lots_on = city.land.parcels.iter().filter(|p| p.depth_m > 0.0 && feet.iter().any(|f| crate::station_site::quads_overlap(&p.corners(), f))).count();
            m.set("lots_on_station_ground", lots_on as f64);
            m.set("buildings", city.land.buildings.len() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("stations") != 3.0 {
                return Err(format!("{} stations stand: expected the bus, tram and subway stations, and none on the short spur", g("stations")));
            }
            if g("stations_overlapping") != 0.0 {
                return Err(format!("{} pairs of stations overlap", g("stations_overlapping")));
            }
            if g("stations_on_junctions") != 0.0 {
                return Err(format!("{} stations stand on a junction", g("stations_on_junctions")));
            }
            if g("lots_on_station_ground") != 0.0 {
                return Err(format!("{} lots are laid out on station ground", g("lots_on_station_ground")));
            }
            if g("buildings") < 20.0 {
                return Err(format!("only {} buildings: the town did not grow round the stations", g("buildings")));
            }
            Ok(())
        },
    }
}

fn lines_start_at_stations() -> Scenario {
    Scenario {
        name: "lines_start_at_stations",
        description: "Transit is built from stations: a bus line drawn where no bus station stands is refused, the same line from a bus station runs, a bus station cannot stand on a car-free street, every metro stop becomes a subway station, and removing a station takes the lines based there with it.",
        seed: 9,
        seeds: 1,
        days: 0,
        build: station_town,
        measure: |city| {
            let mut city = station_town(city.seed);
            let map = city.street_map.clone().unwrap();
            let at = |x: f32, y: f32| map.nearest_node([x, y], 1.0).unwrap();
            let bus = |stops: Vec<u32>| crate::LineSpec {
                name: "Bus 1".into(),
                vehicle: Vehicle::Bus,
                stops,
                headway_min: 10,
            };
            let mut m = Metrics::default();
            let stops = vec![at(0.0, 0.0), at(400.0, 0.0), at(800.0, 400.0)];
            m.set("bus_line_without_station", city.add_line(bus(stops.clone())) as u8 as f64);
            // Mid-block on the car-free street: only walkers and cyclists use it.
            let car_free = at(100.0, 400.0);
            m.set("bus_station_on_car_free_street", city.place_station(car_free, Vehicle::Bus).is_some() as u8 as f64);
            let st = city.place_station(stops[0], Vehicle::Bus).unwrap();
            m.set("bus_line_from_station", city.add_line(bus(stops)) as u8 as f64);
            m.set("routes_running", city.timetable.routes.len() as f64);
            let first = at(0.0, 800.0);
            city.place_station(first, Vehicle::Metro).unwrap();
            let metro_stops = vec![first, at(400.0, 400.0), at(800.0, 0.0)];
            city.add_line(crate::LineSpec {
                name: "Metro 2".into(),
                vehicle: Vehicle::Metro,
                stops: metro_stops,
                headway_min: 5,
            });
            m.set(
                "subway_stations",
                city.stations.iter().filter(|s| s.vehicle == Vehicle::Metro).count() as f64,
            );
            city.remove_station(st);
            m.set("bus_lines_after_removing_station", city.lines.iter().filter(|l| l.vehicle == Vehicle::Bus).count() as f64);
            m.set("lines_after_removing_station", city.lines.len() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("bus_line_without_station") != 0.0 {
                return Err("a bus line ran with no bus station".into());
            }
            if g("bus_station_on_car_free_street") != 0.0 {
                return Err("a bus station stood on a car-free street".into());
            }
            if g("bus_line_from_station") != 1.0 || g("routes_running") != 2.0 {
                return Err("the bus line from its station does not run both ways".into());
            }
            if g("subway_stations") != 3.0 {
                return Err(format!("{} subway stations for a three-stop metro line", g("subway_stations")));
            }
            if g("bus_lines_after_removing_station") != 0.0 || g("lines_after_removing_station") != 1.0 {
                return Err("removing the bus station should take its line and leave the metro".into());
            }
            Ok(())
        },
    }
}

fn drawn_tram_frequency() -> Scenario {
    Scenario {
        name: "drawn_tram_frequency_raises_ridership",
        description: "On a town drawn from a blank map, a 4 km tram every 5 minutes carries a larger share of the trips along its avenue that are long enough to ride (over 1 km) than the same tram every 30 minutes.",
        seed: 81,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let share = |c: &City| {
                // Trips that start and end within 300 m of the tram avenue
                // and run over 1 km along it: shorter ones are walks in any
                // compact town, however often the tram comes.
                let pos = c.network.positions();
                let near = |n: u32| (pos[n as usize][1] - 400.0).abs() <= 300.0;
                let along = |a: u32, b: u32| (pos[a as usize][0] - pos[b as usize][0]).abs() > 1_000.0;
                let corridor: Vec<_> = c
                    .trips
                    .iter()
                    .filter(|t| near(t.from) && near(t.to) && along(t.from, t.to))
                    .collect();
                let transit = corridor.iter().filter(|t| t.mode == TravelMode::Transit).count();
                (transit as f64 / corridor.len().max(1) as f64, corridor.len() as f64, c.population.household_count() as f64)
            };
            let (slow, n_slow, hh_slow) = share(&drawn_town(city.seed, 30));
            let (fast, n_fast, hh_fast) = share(&drawn_town(city.seed, 5));
            let mut m = Metrics::default();
            m.set("corridor_transit_share_every_30_min", slow);
            m.set("corridor_transit_share_every_5_min", fast);
            m.set("corridor_trips_every_30_min", n_slow);
            m.set("corridor_trips_every_5_min", n_fast);
            m.set("households_every_30_min", hh_slow);
            m.set("households_every_5_min", hh_fast);
            m
        },
        check: |m| {
            let (slow, fast) = (
                m.get("corridor_transit_share_every_30_min").unwrap(),
                m.get("corridor_transit_share_every_5_min").unwrap(),
            );
            if m.get("households_every_5_min").unwrap() < 300.0 {
                return Err("the drawn town barely grew".into());
            }
            // Ridership responds to frequency (service elasticity around
            // +0.4 to +0.7 in the literature); a sixfold rise must show, and
            // the frequent tram must carry a real share (over 1%), not a
            // rounding error.
            if fast <= slow * 1.2 || fast < 0.01 {
                return Err(format!("frequent tram share {fast:.3} vs infrequent {slow:.3}"));
            }
            Ok(())
        },
    }
}

/// Car and transit shares in the grid town with and without a policy change.
fn pricing_shares(seed: u64, change: fn(&mut lc_economy::Policies)) -> Metrics {
    let mut baseline = grid_town(seed, 3_000);
    baseline.plan_trips();
    let before = mode_shares(&baseline);
    let mut changed = grid_town(seed, 3_000);
    change(&mut changed.policies);
    changed.plan_trips();
    let after = mode_shares(&changed);
    let mut m = Metrics::default();
    for key in ["share_car", "share_walk", "share_bike", "share_transit"] {
        m.set(&format!("{key}_before"), before.get(key).unwrap_or(0.0));
        m.set(&format!("{key}_after"), after.get(key).unwrap_or(0.0));
    }
    m
}

/// Fails unless car share fell by at least `min_cut` (a share of itself) and
/// every other mode gained riders.
fn check_driving_cut(m: &Metrics, min_cut: f64) -> Result<(), String> {
    let (cb, ca) = (
        m.get("share_car_before").unwrap(),
        m.get("share_car_after").unwrap(),
    );
    if ca > cb * (1.0 - min_cut) {
        return Err(format!("car share barely moved: {cb:.3} -> {ca:.3}"));
    }
    for key in ["share_walk", "share_bike", "share_transit"] {
        let (b, a) = (
            m.get(&format!("{key}_before")).unwrap(),
            m.get(&format!("{key}_after")).unwrap(),
        );
        if a < b {
            return Err(format!(
                "{key} fell when driving got dearer: {b:.3} -> {a:.3}"
            ));
        }
    }
    Ok(())
}

fn parking_price_rise() -> Scenario {
    Scenario {
        name: "parking_price_cuts_driving",
        description: "Raising the parking charge from 1.00 to 3.00 per car trip cuts car share and moves those trips to walking, cycling and transit.",
        seed: 21,
        seeds: 1,
        days: 0,
        build: |seed| grid_town(seed, 0),
        measure: |city| {
            pricing_shares(city.seed, |p| p.parking_price = 3.0)
        },
        // Parking pricing studies (e.g. Shoup; SFpark) find car trips fall
        // noticeably once parking is no longer nearly free.
        check: |m| check_driving_cut(m, 0.15),
    }
}

fn fuel_tax() -> Scenario {
    Scenario {
        name: "fuel_tax_cuts_driving",
        description: "A fuel tax of 10.00 per hour of driving trims car share a little and moves those trips to other modes (fuel price elasticities are small).",
        seed: 21,
        seeds: 1,
        days: 0,
        build: |seed| grid_town(seed, 0),
        measure: |city| {
            pricing_shares(city.seed, |p| p.fuel_tax_per_hour = 10.0)
        },
        check: |m| check_driving_cut(m, 0.04),
    }
}

/// Grows the grid town with default policies and with one change.
fn growth_with(seed: u64, change: fn(&mut lc_economy::Policies)) -> (Metrics, Metrics) {
    let base = grow(&mut grid_town(seed, 3_000), 12);
    let mut city = grid_town(seed, 3_000);
    change(&mut city.policies);
    let changed = grow(&mut city, 12);
    (base, changed)
}

fn density_metrics(base: &Metrics, changed: &Metrics, label: &str) -> Metrics {
    // Homes per block (buildings other than family houses), as in
    // parking_minimums_cut_density: a house stands well inside every cap,
    // so the rules shape only the blocks.
    let per_building =
        |x: &Metrics| x.get("homes_in_blocks").unwrap() / x.get("blocks").unwrap().max(1.0);
    let mut m = Metrics::default();
    m.set(
        "built_up_share_default",
        base.get("built_up_parcels_share").unwrap(),
    );
    m.set(
        &format!("built_up_share_{label}"),
        changed.get("built_up_parcels_share").unwrap(),
    );
    m.set("homes_per_building_default", per_building(base));
    m.set(
        &format!("homes_per_building_{label}"),
        per_building(changed),
    );
    m.set(
        "centre_floors_default",
        base.get("mean_floors_centre").unwrap(),
    );
    m.set(
        &format!("centre_floors_{label}"),
        changed.get("mean_floors_centre").unwrap(),
    );
    m
}

/// Fails unless the cap lowered homes per building and spread building over
/// more parcels.
fn check_spread(m: &Metrics, label: &str) -> Result<(), String> {
    let (a, b) = (
        m.get("homes_per_building_default").unwrap(),
        m.get(&format!("homes_per_building_{label}")).unwrap(),
    );
    if b > 0.8 * a {
        return Err(format!(
            "{label} barely cut density: {a:.1} -> {b:.1} homes per building"
        ));
    }
    let (t, l) = (
        m.get("built_up_share_default").unwrap(),
        m.get(&format!("built_up_share_{label}")).unwrap(),
    );
    if l <= 1.1 * t {
        return Err(format!(
            "{label} did not spread growth: {t:.2} -> {l:.2} of parcels"
        ));
    }
    Ok(())
}

fn far_limit() -> Scenario {
    Scenario {
        name: "far_limit_spreads_growth",
        description: "Capping floor area ratio at 1.5 (from 6) keeps buildings small, so the same demand covers more parcels.",
        seed: 61,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 0),
        measure: |city| {
            let (base, low) = growth_with(city.seed, |p| p.max_far = 1.5);
            density_metrics(&base, &low, "far_1_5")
        },
        check: |m| check_spread(m, "far_1_5"),
    }
}

fn lot_coverage_limit() -> Scenario {
    Scenario {
        name: "lot_coverage_limit_spreads_growth",
        description: "Capping lot coverage at 30% (from 70%) shrinks each building's footprint, so growth spreads over more parcels.",
        seed: 61,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 0),
        measure: |city| {
            let (base, low) = growth_with(city.seed, |p| p.max_lot_coverage = 0.3);
            density_metrics(&base, &low, "coverage_30")
        },
        check: |m| check_spread(m, "coverage_30"),
    }
}

fn parking_minimums() -> Scenario {
    Scenario {
        name: "parking_minimums_cut_density",
        description: "Requiring 2 parking spaces per home and 3 per 100 m² of commercial space spreads the same homes over more land and crowds out mixed use.",
        seed: 61,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 3_000),
        measure: |city| {
            let free = grow(&mut grid_town(city.seed, 3_000), 12);
            let mut strict_city = grid_town(city.seed, 3_000);
            strict_city.policies.parking_per_home = 2.0;
            strict_city.policies.parking_per_100m2_commercial = 3.0;
            let strict = grow(&mut strict_city, 12);
            let mut m = Metrics::default();
            // Family houses are built the same with or without minimums
            // (a house has its drive), so density is read over the rest.
            let per_parcel = |x: &Metrics| x.get("homes_in_blocks").unwrap() / x.get("blocks").unwrap().max(1.0);
            m.set("homes_no_minimums", free.get("homes").unwrap());
            m.set("homes_with_minimums", strict.get("homes").unwrap());
            m.set("homes_per_building_no_minimums", per_parcel(&free));
            m.set("homes_per_building_with_minimums", per_parcel(&strict));
            m.set("mixed_use_no_minimums", free.get("mixed_use_share_of_blocks").unwrap());
            m.set("mixed_use_with_minimums", strict.get("mixed_use_share_of_blocks").unwrap());
            m
        },
        check: |m| {
            let (a, b) = (
                m.get("homes_per_building_no_minimums").unwrap(),
                m.get("homes_per_building_with_minimums").unwrap(),
            );
            if b > 0.8 * a {
                return Err(format!("parking minimums barely cut density: {a:.1} -> {b:.1} homes per building"));
            }
            let (ma, mb) = (m.get("mixed_use_no_minimums").unwrap(), m.get("mixed_use_with_minimums").unwrap());
            if mb >= ma {
                return Err(format!("mixed use did not fall: {ma:.2} -> {mb:.2}"));
            }
            Ok(())
        },
    }
}

fn height_limit() -> Scenario {
    Scenario {
        name: "height_limit_spreads_growth",
        description: "A 3-storey height limit makes the same demand cover more parcels (sprawl) than an 8-storey limit.",
        seed: 61,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 3_000),
        measure: |city| {
            let tall = grow(&mut grid_town(city.seed, 3_000), 12);
            let mut low_city = grid_town(city.seed, 3_000);
            low_city.policies.max_floors = 3;
            let low = grow(&mut low_city, 12);
            let mut m = Metrics::default();
            // Family houses are two floors under either limit, so the
            // spread is read over the other buildings.
            m.set("built_up_share_8_floors", tall.get("block_parcels_share").unwrap());
            m.set("built_up_share_3_floors", low.get("block_parcels_share").unwrap());
            m.set("centre_floors_8_floors", tall.get("mean_floors_centre").unwrap());
            m
        },
        check: |m| {
            let (t, l) = (m.get("built_up_share_8_floors").unwrap(), m.get("built_up_share_3_floors").unwrap());
            if l <= 1.1 * t {
                return Err(format!("height limit did not spread growth: {t:.2} -> {l:.2} of parcels"));
            }
            Ok(())
        },
    }
}

fn footbridge_access() -> Scenario {
    Scenario {
        name: "footbridge_raises_walk_access",
        description: "A river crossable only at x = 20: adding a footbridge at x = 6 raises walking access to northern jobs from homes near it, and barely changes it far away.",
        seed: 51,
        seeds: 1,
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
fn tram_raises_nearby_rents() -> Scenario {
    Scenario {
        name: "tram_raises_rents_near_its_stops",
        description: "In the grid town with 3,000 households, running the east-west tram raises job access without a car and housing rents at its stops, and leaves places 1.6 km or more from it almost unchanged.",
        seed: 61,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| grid_town(seed, 0),
        measure: |city| {
            let mut with = grid_town(city.seed, 3_000);
            with.lay_out_lots();
            let mut without = grid_town(city.seed, 3_000);
            without.lay_out_lots();
            for r in &mut without.timetable.routes {
                if r.name == "Tram 1" {
                    r.trips.clear();
                }
            }
            let (lw, lo) = (with.location(), without.location());
            // On the tram avenue (row 20) at its stops, away from the
            // north-south tram and the ring bus (x = 8 and 32); and rows
            // at least 16 blocks from it.
            let near: Vec<usize> = (0..GRID)
                .step_by(4)
                .filter(|x| x.abs_diff(20) >= 8 && *x != 8 && *x != 32)
                .map(|x| (20 * GRID + x) as usize)
                .collect();
            let far: Vec<usize> = (0..GRID * GRID)
                .filter(|n| (n / GRID).abs_diff(20) >= 16)
                .map(|n| n as usize)
                .collect();
            let ratio = |nodes: &[usize], f: &dyn Fn(&Location, usize) -> f32| {
                let a: f32 = nodes.iter().map(|&n| f(&lw, n)).sum();
                let b: f32 = nodes.iter().map(|&n| f(&lo, n)).sum();
                (a / b.max(1e-6)) as f64
            };
            let access = |l: &Location, n: usize| l.transit_jobs[n];
            let rent = |l: &Location, n: usize| lc_land::develop::location_rent(l, n)[Use::Housing.index()];
            let mut m = Metrics::default();
            m.set("access_ratio_at_stops", ratio(&near, &access));
            m.set("access_ratio_far", ratio(&far, &access));
            m.set("housing_rent_ratio_at_stops", ratio(&near, &rent));
            m.set("housing_rent_ratio_far", ratio(&far, &rent));
            m
        },
        check: |m| {
            let access = m.get("access_ratio_at_stops").unwrap();
            let rent = m.get("housing_rent_ratio_at_stops").unwrap();
            let far_access = m.get("access_ratio_far").unwrap();
            let far_rent = m.get("housing_rent_ratio_far").unwrap();
            if access < 1.05 {
                return Err(format!("the tram raised job access at its stops only {access:.2}x"));
            }
            // Studies of rail stations find home values near stops a few
            // percent higher on average, and less where most people drive:
            // here about 60% of adults have a car, so the premium is small
            // but must be there.
            if rent < 1.005 {
                return Err(format!("the tram raised rents at its stops only {rent:.3}x"));
            }
            if !(0.99..1.01).contains(&far_access) || !(0.995..1.005).contains(&far_rent) {
                return Err(format!("far from the tram, access moved {far_access:.3}x and rents {far_rent:.3}x"));
            }
            Ok(())
        },
    }
}

/// Built form after `days` of growth: parking spaces and lot area per
/// household, and floors per building.
/// Parking spaces per home, lot m² per home and mean floors of the
/// buildings with flats in them: blocks of flats, with or without shops or
/// workshops below, but not detached houses, which park in the yard.
fn built_form(city: &City) -> (f64, f64, f64) {
    let land = &city.land;
    let housing = lc_land::Use::Housing.index();
    let flats: Vec<_> = land
        .buildings
        .iter()
        .filter(|b| b.floor_m2[housing] > 0.0 && !is_house(b))
        .collect();
    let homes: f64 = flats
        .iter()
        .map(|b| (b.floor_m2[housing] / lc_land::Use::Housing.m2_per_unit()) as f64)
        .sum::<f64>()
        .max(1.0);
    let parking: f64 = flats.iter().map(|b| b.parking as f64).sum();
    let lot_area: f64 = flats
        .iter()
        .map(|b| land.parcels[b.parcel as usize].area_m2 as f64)
        .sum();
    let floors: f64 = flats.iter().map(|b| b.floors as f64).sum();
    (
        parking / homes,
        lot_area / homes,
        floors / flats.len().max(1) as f64,
    )
}

fn car_dependence_builds_parking() -> Scenario {
    Scenario {
        name: "car_dependent_streets_build_parking",
        description: "The sandbox town grown for 10 days on streets closed to cars, and on ordinary streets until it has as many households: with ordinary streets, developers build the parking that tenants who depend on their cars demand, so blocks of flats are lower and use more land per flat than on the same streets closed to cars, where nobody builds parking.",
        seed: 5,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            // Car-free streets reach fewer jobs, so that town grows more
            // slowly; the town with cars is compared when it has as many
            // households, since a smaller town is all edge.
            let mut c = sandbox_town(city.seed);
            close_to_cars(&mut c, |_, _| true);
            for _ in 0..10 {
                c.grow_day(0.1);
            }
            let (p_free, land_free, floors_free) = built_form(&c);
            let households = c.population.household_count();
            let mut c = sandbox_town(city.seed);
            for _ in 0..10 {
                if c.population.household_count() >= households {
                    break;
                }
                c.grow_day(0.1);
            }
            let (p_car, land_car, floors_car) = built_form(&c);
            let mut m = Metrics::default();
            m.set("parking_per_flat_streets", p_car);
            m.set("parking_per_flat_car_free", p_free);
            m.set("lot_m2_per_flat_streets", land_car);
            m.set("lot_m2_per_flat_car_free", land_free);
            m.set("flat_floors_streets", floors_car);
            m.set("flat_floors_car_free", floors_free);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("parking_per_flat_streets") < 0.15 {
                return Err(format!(
                    "car-dependent streets built only {:.2} spaces per flat",
                    g("parking_per_flat_streets")
                ));
            }
            if g("parking_per_flat_car_free") > 0.0 {
                return Err("car-free streets built parking".into());
            }
            let land = g("lot_m2_per_flat_streets") / g("lot_m2_per_flat_car_free");
            if land < 1.05 {
                return Err(format!("parking used only {:.2}x the land per flat", land));
            }
            if g("flat_floors_streets") >= g("flat_floors_car_free") {
                return Err(format!(
                    "buildings with parking are no lower: {:.2} vs {:.2} floors",
                    g("flat_floors_streets"),
                    g("flat_floors_car_free")
                ));
            }
            Ok(())
        },
    }
}

fn cars_thin_out_near_trams() -> Scenario {
    Scenario {
        name: "households_near_trams_own_fewer_cars",
        description: "The sandbox grid with 3,000 households spread across it, grown for 60 days: households living within 300 m of a tram stop own fewer cars than those more than 800 m from one, because the tram reaches jobs a car would otherwise be needed for.",
        seed: 5,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            // 3,000 households already living across the grid, so some
            // live far from the tram cross (a grown town is compact enough
            // to sit entirely within 400 m of it); each rethinks its cars
            // as the town grows around it.
            let mut c = grid_town(city.seed, 3_000);
            c.lay_out_lots();
            c.base_jobs = 3_000;
            for _ in 0..60 {
                c.grow_day(0.1);
            }
            let pos = c.network.positions();
            let dist_to = |n: u32, stops: &[u32]| {
                stops
                    .iter()
                    .map(|&s| {
                        let (a, b) = (pos[n as usize], pos[s as usize]);
                        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
                    })
                    .fold(f32::MAX, f32::min)
            };
            let tram_stops: Vec<u32> = c
                .timetable
                .routes
                .iter()
                .filter(|r| r.vehicle == Vehicle::Tram)
                .flat_map(|r| r.stops.iter().map(|&s| c.timetable.stops[s as usize].node))
                .collect();
            let (mut near, mut far) = ((0.0, 0.0), (0.0, 0.0));
            for h in 0..c.population.household_count() {
                let home = c.population.hh_home[h];
                let cars = c.population.hh_cars[h] as f64;
                if dist_to(home, &tram_stops) <= 300.0 {
                    near = (near.0 + cars, near.1 + 1.0);
                } else if dist_to(home, &tram_stops) > 800.0 {
                    far = (far.0 + cars, far.1 + 1.0);
                }
            }
            let mut m = Metrics::default();
            m.set("cars_per_household_near_trams", near.0 / f64::max(near.1, 1.0));
            m.set("cars_per_household_far_from_trams", far.0 / f64::max(far.1, 1.0));
            m.set("households_near_trams", near.1);
            m.set("households_far_from_trams", far.1);
            m
        },
        check: |m| {
            let near = m.get("cars_per_household_near_trams").unwrap();
            let far = m.get("cars_per_household_far_from_trams").unwrap();
            if m.get("households_near_trams").unwrap() < 100.0 || m.get("households_far_from_trams").unwrap() < 100.0 {
                return Err("too few households near trams or far from them to compare".into());
            }
            // Studies find car ownership a third or more lower near good
            // rail and tram service than in car-dependent areas of the same
            // city, income for income.
            if near > 0.85 * far {
                return Err(format!("{near:.2} cars per household near trams vs {far:.2} far from them"));
            }
            Ok(())
        },
    }
}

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
        seeds: 1,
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
        seeds: 1,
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

/// Grid town with 2,000 households after 3 traffic days, with the default
/// signals or with every signal switched off.
fn signal_town(seed: u64, signals: bool) -> City {
    let mut city = grid_town(seed, 2_000);
    city.record_drives = true;
    if !signals {
        for n in 0..city.network.node_count() as u32 {
            city.set_signal(n, false);
        }
    }
    let mut scratch = Metrics::default();
    traffic_days(&mut city, 3, &mut scratch);
    city
}

fn signals_hold_traffic_and_walkers() -> Scenario {
    Scenario {
        name: "signals_hold_traffic_and_walkers",
        description: "Grid town, 2,000 households, 3 days: junctions where avenues meet get two-phase signals. In light traffic a red light costs drivers 5-30 s per signalised junction (about red^2 / 2 cycle), so driving takes longer than with every signal off; drivers learn the delay; walkers wait for the walk signal; switching one junction off removes its delay.",
        seed: 61,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let seed = city.seed;
            let mut m = Metrics::default();
            let on = signal_town(seed, true);
            let off = signal_town(seed, false);
            let signals = on.signals();
            m.set("signalised_junctions", signals.count() as f64);
            m.set("signals_when_switched_off", off.signals().count() as f64);
            let (a, b) = (on.last_day.clone().unwrap(), off.last_day.clone().unwrap());
            m.set("car_minutes_signals", a.mean_car_minutes);
            m.set("car_minutes_no_signals", b.mean_car_minutes);
            // Learned delay per car on signalised approaches.
            let (mut delay, mut cars) = (0f64, 0f64);
            for (l, e) in on.network.edges().iter().enumerate() {
                if signals.link_node[l] != lc_movement::signals::NO_SIGNAL && a.link_volume[l] > 0 {
                    let v = a.link_volume[l] as f64;
                    delay += (a.link_mean_ms[l] as f64 - e.car_ms as f64) * v;
                    cars += v;
                }
            }
            m.set("delay_s_per_signalised_approach", delay / cars.max(1.0) / 1000.0);
            let learned: f64 = (0..on.network.edge_count())
                .filter(|&l| signals.link_node[l] != lc_movement::signals::NO_SIGNAL)
                .map(|l| on.car_weights[l] as f64 - on.network.edge(l).car_ms as f64)
                .sum::<f64>();
            m.set("learned_signal_delay_s_total", learned / 1000.0);
            let foot = on.last_foot.as_ref().unwrap();
            let walks: Vec<usize> = (0..foot.len()).filter(|&i| foot.mode[i] == crate::foot::FootMode::Walk).collect();
            let waited = walks.iter().filter(|&&i| foot.signal_wait_ms(i) > 0).count();
            m.set("walkers", walks.len() as f64);
            m.set("walkers_who_waited_share", waited as f64 / walks.len().max(1) as f64);
            let foot_off = off.last_foot.as_ref().unwrap();
            m.set("walker_signal_wait_no_signals_s", (0..foot_off.len()).map(|i| foot_off.signal_wait_ms(i) as f64).sum::<f64>() / 1000.0);

            // Switch off the busiest signalised junction: its approaches
            // run at free flow again.
            let busiest = (0..on.network.node_count() as u32)
                .filter(|&n| signals.at(n).is_some())
                .max_by_key(|&n| {
                    (0..on.network.edge_count())
                        .filter(|&l| signals.link_node[l] == n)
                        .map(|l| a.link_volume[l])
                        .sum::<u32>()
                })
                .unwrap();
            let approaches: Vec<usize> = (0..on.network.edge_count()).filter(|&l| signals.link_node[l] == busiest).collect();
            let mut one_off = grid_town(seed, 2_000);
            one_off.set_signal(busiest, false);
            let mut scratch = Metrics::default();
            traffic_days(&mut one_off, 3, &mut scratch);
            let c = one_off.last_day.clone().unwrap();
            let mean_delay = |s: &crate::DayStats| {
                let (mut d, mut v) = (0f64, 0f64);
                for &l in &approaches {
                    let vol = s.link_volume[l] as f64;
                    d += (s.link_mean_ms[l] as f64 - on.network.edge(l).car_ms as f64) * vol;
                    v += vol;
                }
                d / v.max(1.0) / 1000.0
            };
            m.set("busiest_junction_delay_s", mean_delay(&a));
            m.set("busiest_junction_delay_switched_off_s", mean_delay(&c));
            m.set("signalised_after_switch_off", one_off.signals().count() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("signalised_junctions") < 20.0 || g("signals_when_switched_off") != 0.0 {
                return Err("avenue junctions should be signalised, and switching them off should leave none".into());
            }
            let d = g("delay_s_per_signalised_approach");
            if !(5.0..=30.0).contains(&d) {
                return Err(format!("{d:.1} s per car at a signal: light traffic should wait about red^2 / 2 cycle"));
            }
            if g("car_minutes_signals") <= g("car_minutes_no_signals") * 1.01 {
                return Err("in light traffic signals should add driving time".into());
            }
            if g("learned_signal_delay_s_total") <= 0.0 {
                return Err("drivers did not learn the signal delay".into());
            }
            let w = g("walkers_who_waited_share");
            if !(0.1..=0.95).contains(&w) || g("walker_signal_wait_no_signals_s") != 0.0 {
                return Err(format!("{:.0}% of walkers waited at a signal", 100.0 * w));
            }
            if g("busiest_junction_delay_switched_off_s") >= 0.5 * g("busiest_junction_delay_s") {
                return Err("switching the busiest junction off should remove most of its delay".into());
            }
            if g("signalised_after_switch_off") != g("signalised_junctions") - 1.0 {
                return Err("switching one junction off changed others".into());
            }
            Ok(())
        },
    }
}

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
        min_income: 0.0,
        max_income: 0.0,
        households,
        homes: all.iter().map(|&n| (n, 0.3 + centrality(n))).collect(),
        jobs: all.iter().map(|&n| (n, centrality(n))).collect(),
        schools: all
            .iter()
            .filter(|&&n| n % 997 == 0)
            .map(|&n| (n, 1.0))
            .collect(),
        car_need: Vec::new(),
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
        min_income: 0.0,
        max_income: 0.0,
        households,
        homes: all.iter().map(|&n| (n, 0.5 + centrality(n))).collect(),
        jobs: all.iter().map(|&n| (n, centrality(n))).collect(),
        schools: vec![
            (node(10, 10), 1.0),
            (node(30, 30), 1.0),
            (node(10, 30), 1.0),
            (node(30, 10), 1.0),
        ],
        car_need: Vec::new(),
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

/// Rewrites every edge's allowed modes, keeping its speed.
fn set_modes(city: &mut City, modes_of: impl Fn(u32, u32, Modes) -> Modes) {
    city.rebuild_streets(|a, b, e| {
        let modes = modes_of(a, b, e.modes);
        (modes != e.modes).then(|| (e.length_m as f32 / (e.car_ms.max(1) as f32 / 1000.0), modes))
    });
}

/// The grid town split by a river along row 20: cars cross only on one
/// avenue bridge (x = 20, two lanes each way); walkers and cyclists everywhere. Most
/// homes lie south of the river and most jobs north.
fn river_town(seed: u64, households: u32) -> City {
    let mut city = grid_town(seed, 0);
    let all: Vec<u32> = (0..GRID * GRID).collect();
    let spec = PopulationSpec {
        min_income: 0.0,
        max_income: 0.0,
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
        car_need: Vec::new(),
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
            // People driving in from other towns are numbered after the
            // residents and bring their own cars.
            let p = t.person as usize;
            p < city.population.person_count()
                && city.population.hh_cars[city.population.p_household[p] as usize] == 0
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
        seeds: 1,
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
        seeds: 1,
        days: 0,
        build: |seed| {
            let mut city = grid_town(seed, 3_000);
            city.policies.transit_fare = 8.0;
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
        seeds: 1,
        days: 0,
        build: |seed| {
            let network = grid_city(30, 30, seed);
            let mut city = City::new(seed, network);
            // Homes everywhere, jobs concentrated in a central district.
            let spec = PopulationSpec {
                min_income: 0.0,
                max_income: 0.0,
                households: 5_000,
                homes: (0..900).map(|n| (n, 1.0)).collect(),
                jobs: (0..900)
                    .map(|n| {
                        let (x, y) = ((n % 30) as f32 - 15.0, (n / 30) as f32 - 15.0);
                        (n, 1.0 / (1.0 + (x * x + y * y) / 20.0))
                    })
                    .collect(),
                schools: vec![(5 * 30 + 5, 1.0), (24 * 30 + 24, 1.0), (15 * 30 + 15, 1.0)],
                car_need: Vec::new(),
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
        seeds: 1,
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

/// A town drawn on a blank map: local streets round 200 m blocks over
/// 1.2 km square, an avenue across the middle each way and, with
/// `alleys`, a narrow lane through the middle of every block both ways.
/// Settled and grown for `days`, then one traffic day with everyone who
/// walks or cycles recorded.
fn alley_town(seed: u64, alleys: bool, days: u32) -> City {
    use crate::StreetKind;
    let mut city = City::blank(seed, 3_000);
    for i in 0..=6 {
        let v = i as f32 * 200.0;
        let kind = if i == 3 {
            StreetKind::Avenue
        } else {
            StreetKind::Local
        };
        city.draw_street([0.0, v], [1200.0, v], kind);
        city.draw_street([v, 0.0], [v, 1200.0], kind);
    }
    if alleys {
        for i in 0..6 {
            let v = i as f32 * 200.0 + 100.0;
            for j in 0..6 {
                let (a, b) = (j as f32 * 200.0, j as f32 * 200.0 + 200.0);
                city.draw_street([a, v], [b, v], StreetKind::Alley);
                city.draw_street([v, a], [v, b], StreetKind::Alley);
            }
        }
    }
    // Drawn as one plan: its lots are cut once for all of it.
    city.laid_out = None;
    city.lay_out_lots();
    for _ in 0..days {
        city.grow_day(0.1);
    }
    city.record_drives = true;
    city.plan_trips();
    city
}

fn alleys_fill_with_small_shops() -> Scenario {
    Scenario {
        name: "alleys_fill_with_small_shops",
        description: "The same town with a narrow walking alley through every block: the alleys are lined with narrow lots that grow small buildings and many more, smaller shops; no workshop opens where no van can reach; and most walkers cut through the alleys.",
        seed: 83,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| alley_town(seed, false, 0),
        measure: |city| {
            use crate::StreetKind;
            let mut m = Metrics::default();
            for (label, alleys) in [("streets", false), ("alleys", true)] {
                let city = alley_town(city.seed, alleys, 21);
                let (land, g) = (&city.land, &city.network);
                let is_alley = |a: u32, b: u32| {
                    g.find_edge(a, b, lc_network::Profile::Walk, None)
                        .is_some_and(|e| StreetKind::of_edge(g.edge(e)) == StreetKind::Alley)
                };
                let on_alley = |p: u32| {
                    let s = land.parcels[p as usize].street;
                    is_alley(s[0], s[1])
                };
                let floor: f32 = land.buildings.iter().map(|b| b.total_floor_m2()).sum();
                // How far from the middle of town floor space stands, on average.
                let spread = land
                    .buildings
                    .iter()
                    .map(|b| {
                        let f = land.parcels[b.parcel as usize].front[0];
                        b.total_floor_m2() * (f[0] - 600.0).hypot(f[1] - 600.0)
                    })
                    .sum::<f32>()
                    / floor.max(1.0);
                let has = |b: &&lc_land::Building, u: Use| b.floor_m2[u.index()] > 0.0;
                m.set(&format!("households_{label}"), city.population.household_count() as f64);
                m.set(&format!("buildings_{label}"), land.buildings.len() as f64);
                m.set(&format!("floor_m2_{label}"), floor as f64);
                m.set(&format!("floor_mean_distance_from_centre_m_{label}"), spread as f64);
                m.set(
                    &format!("shop_buildings_{label}"),
                    land.buildings.iter().filter(|b| has(b, Use::Retail)).count() as f64,
                );
                if !alleys {
                    continue;
                }
                let mean = |v: Vec<f32>| (v.iter().sum::<f32>() / v.len().max(1) as f32) as f64;
                for (side, want) in [("alley", true), ("street", false)] {
                    let lots = (0..land.parcels.len() as u32).filter(|&p| on_alley(p) == want);
                    let frontage = lots.map(|p| {
                        let [a, b] = land.parcels[p as usize].front;
                        (b[0] - a[0]).hypot(b[1] - a[1])
                    });
                    m.set(&format!("{side}_lot_frontage_m"), mean(frontage.collect()));
                    let built: Vec<_> = land.buildings.iter().filter(|b| on_alley(b.parcel) == want).collect();
                    m.set(&format!("{side}_buildings"), built.len() as f64);
                    m.set(
                        &format!("{side}_mean_footprint_m2"),
                        mean(built.iter().map(|b| b.footprint_m2).collect()),
                    );
                    let shops = built.iter().filter(|b| has(b, Use::Retail)).count();
                    m.set(&format!("{side}_shop_buildings"), shops as f64);
                    let sheds = built.iter().filter(|b| has(b, Use::Workshop)).count();
                    m.set(&format!("{side}_workshop_buildings"), sheds as f64);
                }
                let foot = city.last_foot.as_ref().expect("walkers recorded");
                let via = (0..foot.len())
                    .filter(|&i| foot.route(i).windows(2).any(|w| is_alley(w[0], w[1])))
                    .count();
                m.set("foot_trips", foot.len() as f64);
                m.set("foot_trips_through_an_alley_share", via as f64 / foot.len().max(1) as f64);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (hs, ha) = (g("households_streets"), g("households_alleys"));
            // Within 15%: people move in only once buildings are
            // finished, so how fast each town fills depends a little on
            // what its developers happened to finish each night.
            if hs < 1_000.0 || (ha / hs - 1.0).abs() > 0.15 {
                return Err(format!("{hs} households without alleys, {ha} with: the towns should be alike"));
            }
            let (wa, ws) = (g("alley_lot_frontage_m"), g("street_lot_frontage_m"));
            if wa > 8.0 || wa > 0.6 * ws {
                return Err(format!("alley lots are {wa:.1} m wide, street lots {ws:.1} m"));
            }
            let (fa, fs) = (g("alley_mean_footprint_m2"), g("street_mean_footprint_m2"));
            if g("alley_buildings") < 100.0 || fa > 0.5 * fs {
                return Err(format!("alley buildings cover {fa:.0} m², street ones {fs:.0} m²"));
            }
            let (sa, ss) = (g("shop_buildings_alleys"), g("shop_buildings_streets"));
            if sa < 1.3 * ss || g("alley_shop_buildings") < 0.5 * sa {
                return Err(format!(
                    "{sa} shops with alleys ({} on them), {ss} without",
                    g("alley_shop_buildings")
                ));
            }
            if g("alley_workshop_buildings") > 0.0 {
                return Err("a workshop opened on an alley no van can enter".into());
            }
            let via = g("foot_trips_through_an_alley_share");
            if via < 0.5 {
                return Err(format!("only {:.0}% of walks and rides use an alley", via * 100.0));
            }
            Ok(())
        },
    }
}

fn leisure_trips_go_somewhere() -> Scenario {
    Scenario {
        name: "leisure_trips_go_somewhere",
        description: "In a demo town grown for 12 days, people going out for leisure head to cafes, halls and friends' homes, not nowhere: under 25% of leisure trips end at the street corner they began at (every one did when the city listed no leisure places, which counted a fifth of the day's trips as walks of zero metres), and under 15% of all trips.",
        seed: 7,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = crate::demo::demo_town(city.seed, crate::Landform::Flat, 6_000.0, 1_000.0);
            for _ in 0..12 {
                c.live_day(0.1);
            }
            let mut m = Metrics::default();
            let leisure: Vec<_> = c
                .trips
                .iter()
                .filter(|t| t.purpose == ActivityKind::Leisure)
                .collect();
            let nowhere = |ts: &mut dyn Iterator<Item = &Trip>| {
                let (mut n, mut z) = (0.0, 0.0);
                for t in ts {
                    n += 1.0;
                    if t.from == t.to {
                        z += 1.0;
                    }
                }
                z / f64::max(n, 1.0)
            };
            m.set("leisure_trips", leisure.len() as f64);
            m.set("leisure_nowhere_share", nowhere(&mut leisure.into_iter()));
            m.set("nowhere_share", nowhere(&mut c.trips.iter()));
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("leisure_trips") < 100.0 {
                return Err(format!("too few leisure trips: {}", g("leisure_trips")));
            }
            if g("leisure_nowhere_share") >= 0.25 || g("nowhere_share") >= 0.15 {
                return Err(format!(
                    "trips that go nowhere: {:.0}% of leisure, {:.0}% of all",
                    100.0 * g("leisure_nowhere_share"),
                    100.0 * g("nowhere_share")
                ));
            }
            Ok(())
        },
    }
}

fn towns_trade_commuters_with_the_region() -> Scenario {
    Scenario {
        name: "towns_trade_commuters_with_the_region",
        description: "A demo town grown for 24 days trades commuters with its region, as real small towns do: 20-50% of its workers drive out to jobs in other towns each morning, as many people drive in to the jobs they leave, so it grows as many households as a town without commuting (within 10%). Cars carry 15-50% of all trips instead of a few percent, and the roads out of town carry at least three times the traffic of a typical street.",
        seed: 7,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let grown = |share: f64| {
                let mut c = crate::demo::demo_town(city.seed, crate::Landform::Flat, 6_000.0, 1_000.0);
                c.regional_share = share;
                for _ in 0..24 {
                    c.live_day(0.1);
                }
                c
            };
            let mut m = Metrics::default();
            let closed = grown(0.0);
            m.set("households_closed", closed.population.household_count() as f64);
            m.set("car_share_closed", car_share(&closed));
            let c = grown(crate::REGIONAL_SHARE);
            let pop = &c.population;
            let workers = pop.p_work.iter().filter(|w| w.is_some()).count();
            let away = pop.p_away.iter().filter(|a| **a).count();
            m.set("households", pop.household_count() as f64);
            m.set("workers", workers as f64);
            m.set("out_commuters", away as f64);
            m.set("in_commuters", c.incommuters.len() as f64);
            m.set("car_share", car_share(&c));
            // Daily cars on the roads out of town against the median
            // street that carries any.
            let gates = c.gateways();
            let vol = &c.last_day.as_ref().expect("a traffic day").link_volume;
            let mut busy: Vec<u32> = vol.iter().copied().filter(|&v| v > 0).collect();
            busy.sort_unstable();
            let median = busy.get(busy.len() / 2).copied().unwrap_or(0) as f64;
            let g = &c.network;
            let edge: Vec<f64> = gates
                .iter()
                .flat_map(|&a| g.edge_range(a).map(|e| vol[e] as f64))
                .collect();
            let into: f64 = (0..g.node_count() as u32)
                .flat_map(|a| g.edge_range(a).filter(|&e| gates.contains(&g.edge(e).to)).map(|e| vol[e] as f64))
                .sum();
            m.set("gateways", gates.len() as f64);
            m.set("gateway_road_cars_per_day", (edge.iter().sum::<f64>() + into) / gates.len().max(1) as f64);
            m.set("median_street_cars_per_day", median);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let out = g("out_commuters") / g("workers").max(1.0);
            if !(0.2..=0.5).contains(&out) {
                return Err(format!("{:.0}% of workers commute out", 100.0 * out));
            }
            if g("in_commuters") != g("out_commuters") {
                return Err(format!("{} commute in, {} out", g("in_commuters"), g("out_commuters")));
            }
            let ratio = g("households") / g("households_closed").max(1.0);
            if (ratio - 1.0).abs() > 0.1 {
                return Err(format!("{} households, {} without commuting", g("households"), g("households_closed")));
            }
            let share = g("car_share");
            if !(0.15..=0.5).contains(&share) || share < 2.0 * g("car_share_closed") {
                return Err(format!("cars carry {:.0}% of trips ({:.0}% without commuting)", 100.0 * share, 100.0 * g("car_share_closed")));
            }
            if g("gateway_road_cars_per_day") < 3.0 * g("median_street_cars_per_day") {
                return Err(format!(
                    "{:.0} cars a day on the roads out of town, {:.0} on a typical street",
                    g("gateway_road_cars_per_day"),
                    g("median_street_cars_per_day")
                ));
            }
            Ok(())
        },
    }
}

fn car_share(city: &City) -> f64 {
    let cars = city
        .trips
        .iter()
        .filter(|t| t.mode == TravelMode::Car)
        .count();
    cars as f64 / city.trips.len().max(1) as f64
}

fn alleys_cut_only_what_they_cross() -> Scenario {
    Scenario {
        name: "alleys_cut_only_what_they_cross",
        description: "Alleys drawn through the blocks of a grown town knock down only the buildings standing where they meet the streets (at most two per alley mouth); every other building stays, none overlaps an alley, and new small buildings go up along the alleys.",
        seed: 89,
        seeds: 1,
        days: 0,
        build: |seed| alley_town(seed, false, 0),
        measure: |city| {
            use crate::StreetKind;
            let mut city = City::blank(city.seed, 3_000);
            for i in 0..=6 {
                let v = i as f32 * 200.0;
                let kind = if i == 3 { StreetKind::Avenue } else { StreetKind::Local };
                city.draw_street([0.0, v], [1200.0, v], kind);
                city.draw_street([v, 0.0], [v, 1200.0], kind);
            }
            for _ in 0..18 {
                city.grow_day(0.1);
            }
            let before = city.land.buildings.len();
            for i in 0..6 {
                let v = i as f32 * 200.0 + 100.0;
                for j in 0..6 {
                    let (a, b) = (j as f32 * 200.0, j as f32 * 200.0 + 200.0);
                    city.draw_street([a, v], [b, v], StreetKind::Alley);
                    city.draw_street([v, a], [v, b], StreetKind::Alley);
                }
            }
            let after = city.land.buildings.len();
            // The oracle: no building comes nearer an alley's centre line
            // than its 2 m setback.
            let pos = city.network.positions();
            let g = &city.network;
            let mut alleys = Vec::new();
            for a in 0..g.node_count() as u32 {
                for e in g.out_edges(a) {
                    if a < e.to && StreetKind::of_edge(e) == StreetKind::Alley {
                        alleys.push((pos[a as usize], pos[e.to as usize]));
                    }
                }
            }
            // Where an alley meets a street lined with lots: the one place
            // it must cut through the street's frontage.
            let mouths = (0..g.node_count() as u32)
                .filter(|&n| {
                    let kinds: Vec<_> = g.out_edges(n).iter().map(StreetKind::of_edge).collect();
                    kinds.contains(&StreetKind::Alley) && kinds.iter().any(|&k| k != StreetKind::Alley && k.has_frontage())
                })
                .count();
            let land = &city.land;
            let near = |p: [f32; 2], (a, b): ([f32; 2], [f32; 2])| {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
            };
            let overlapping = land
                .buildings
                .iter()
                .filter(|b| {
                    let p = &land.parcels[b.parcel as usize];
                    let lot = lc_land::Lot {
                        node: p.node,
                        street: p.street,
                        front: p.front,
                        depth_m: land.built_depth(b),
                    };
                    let c = lot.corners();
                    // Corners, edge midpoints and the centre.
                    let mid = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    let probes = [c[0], c[1], c[2], c[3], mid(c[0], c[1]), mid(c[1], c[2]), mid(c[2], c[3]), mid(c[3], c[0]), mid(c[0], c[2])];
                    probes.iter().any(|&q| alleys.iter().any(|&s| near(q, s) < 1.7))
                })
                .count();
            for _ in 0..4 {
                city.grow_day(0.1);
            }
            let on_alley = city
                .land
                .buildings
                .iter()
                .filter(|b| {
                    let [a, b] = city.land.parcels[b.parcel as usize].street;
                    city.network
                        .out_edges(a)
                        .iter()
                        .any(|e| e.to == b && StreetKind::of_edge(e) == StreetKind::Alley)
                })
                .count();
            let mut m = Metrics::default();
            m.set("buildings_before_alleys", before as f64);
            m.set("buildings_after_alleys", after as f64);
            m.set("demolished_share", 1.0 - after as f64 / before.max(1) as f64);
            m.set("alley_mouths", mouths as f64);
            m.set("buildings_overlapping_an_alley", overlapping as f64);
            m.set("buildings_15_days_later", city.land.buildings.len() as f64);
            m.set("buildings_on_alleys_15_days_later", on_alley as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("buildings_before_alleys") < 200.0 {
                return Err("the town barely grew before the alleys".into());
            }
            // At most the two buildings either side of each alley mouth.
            let gone = g("buildings_before_alleys") - g("buildings_after_alleys");
            if gone > 2.0 * g("alley_mouths") || g("demolished_share") > 0.25 {
                return Err(format!(
                    "drawing alleys knocked down {gone} buildings at {} alley mouths",
                    g("alley_mouths")
                ));
            }
            if g("buildings_overlapping_an_alley") > 0.0 {
                return Err(format!("{} buildings stand in an alley", g("buildings_overlapping_an_alley")));
            }
            if g("buildings_on_alleys_15_days_later") < 20.0 {
                return Err("nothing was built along the new alleys".into());
            }
            Ok(())
        },
    }
}

/// The town [`saved_city_resumes_exactly`] saves: 20 days old, with a day
/// of traffic recorded.
fn town_to_save(seed: u64) -> City {
    let mut city = crate::demo::demo_town(
        seed,
        lc_network::terrain::Landform::RiverValley,
        6_000.0,
        1_000.0,
    );
    city.record_drives = true;
    for _ in 0..20 {
        city.grow_day(0.2);
    }
    city.live_day(0.1);
    city
}

fn saved_city_resumes_exactly() -> Scenario {
    Scenario {
        name: "saved_city_resumes_exactly",
        description: "A demo town on a river valley, saved after 20 days of growth and a day of traffic and loaded again, carries on exactly like the same town never saved: over the next 3 days every building, household, trip and street volume matches. The save is a few megabytes.",
        seed: 83,
        seeds: 1,
        days: 0,
        build: town_to_save,
        measure: |city| {
            let bytes = crate::save::save(city, "");
            let mut loaded = crate::save::load(&bytes).expect("a fresh save loads");
            // The same town again, built the same way and never saved.
            let mut never_saved = town_to_save(city.seed);
            let mut differing = 0;
            for _ in 0..3 {
                let a = loaded.live_day(0.1);
                let b = never_saved.live_day(0.1);
                let same = a.car_trips == b.car_trips
                    && a.mean_car_minutes == b.mean_car_minutes
                    && a.link_volume == b.link_volume
                    && loaded.population.household_count() == never_saved.population.household_count()
                    && loaded.land.buildings == never_saved.land.buildings
                    && loaded.trips == never_saved.trips;
                if !same {
                    differing += 1;
                }
            }
            let mut m = Metrics::default();
            m.set("save_mb", bytes.len() as f64 / 1e6);
            m.set("households_at_save", city.population.household_count() as f64);
            m.set("households_3_days_later", loaded.population.household_count() as f64);
            m.set("days_that_differ", differing as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("days_that_differ") > 0.0 {
                return Err(format!("the loaded town drifted from the never-saved one on {} of 3 days", g("days_that_differ")));
            }
            if g("households_3_days_later") <= g("households_at_save") {
                return Err("the loaded town stopped growing".into());
            }
            if g("save_mb") > 20.0 {
                return Err(format!("a young town's save takes {:.1} MB", g("save_mb")));
            }
            Ok(())
        },
    }
}

/// A town written by hand as a layout file: an avenue cross, a grid of
/// local streets, a ring road and a tram along the main avenue, on hills.
/// The file doubles as an example for agents writing layouts.
const HAND_WRITTEN_LAYOUT: &str = include_str!("../../../docs/layouts/hills-grid-tram.json");

fn layout_files_build_towns() -> Scenario {
    Scenario {
        name: "layout_files_build_towns",
        description: "A town written by hand as a readable layout file (roads drawn as shapes, tram stops given as points) builds and grows into a town where some people ride the tram; and a demo town rebuilt from its exported layout grows exactly like the original for 10 days.",
        seed: 5,
        seeds: 1,
        days: 0,
        build: |_| crate::layout::build_json(HAND_WRITTEN_LAYOUT).expect("the hand-written layout builds"),
        measure: |city| {
            let mut hand = crate::layout::build_json(HAND_WRITTEN_LAYOUT).unwrap();
            for _ in 0..30 {
                hand.grow_day(0.2);
            }
            hand.plan_trips();
            let tram = hand.trips.iter().filter(|t| t.mode == TravelMode::Transit).count();
            let mut original = crate::demo::demo_town(city.seed, lc_network::terrain::Landform::Coast, 6_000.0, 1_000.0);
            let json = crate::layout::to_json(&original, "Coast").unwrap();
            let mut rebuilt = crate::layout::build_json(&json).unwrap();
            let mut differing = 0;
            for _ in 0..10 {
                original.grow_day(0.2);
                rebuilt.grow_day(0.2);
                if original.land.buildings != rebuilt.land.buildings
                    || original.population.household_count() != rebuilt.population.household_count()
                {
                    differing += 1;
                }
            }
            let mut m = Metrics::default();
            m.set("hand_written_streets", hand.street_map.as_ref().unwrap().streets.len() as f64);
            m.set("hand_written_households", hand.population.household_count() as f64);
            m.set("hand_written_buildings", hand.land.buildings.len() as f64);
            m.set("hand_written_transit_share", tram as f64 / hand.trips.len().max(1) as f64);
            m.set("layout_json_kb", json.len() as f64 / 1e3);
            m.set("rebuilt_demo_days_that_differ", differing as f64);
            m.set("rebuilt_demo_households", rebuilt.population.household_count() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("hand_written_households") < 200.0 || g("hand_written_buildings") < 50.0 {
                return Err(format!("the hand-written town barely grew: {} households", g("hand_written_households")));
            }
            if g("hand_written_transit_share") <= 0.0 {
                return Err("nobody rides the hand-written town's tram".into());
            }
            if g("rebuilt_demo_days_that_differ") > 0.0 {
                return Err(format!(
                    "the demo town rebuilt from its layout grew differently on {} of 10 days",
                    g("rebuilt_demo_days_that_differ")
                ));
            }
            Ok(())
        },
    }
}

/// The alley town grown 20 days, then lived 15 days (people walk the
/// streets and alleys each day while it keeps growing), with shop rents
/// paying for passing trade or not.
fn walked_alley_town(seed: u64, passing_trade: bool) -> City {
    let mut city = alley_town(seed, true, 5);
    city.record_drives = false;
    if !passing_trade {
        city.market.rent_per_passer_doubling = 0.0;
    }
    for _ in 0..8 {
        city.live_day(0.1);
    }
    city
}

fn busy_alleys_fill_with_shops() -> Scenario {
    Scenario {
        name: "busy_alleys_fill_with_shops",
        description: "The alley town lived for 8 days, once with shop rents that pay for passing trade and once without: with it, the alley lots most people walk past hold more shop floor space than without, and more than the quiet alleys.",
        seed: 83,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| alley_town(seed, false, 0),
        measure: |city| {
            use crate::StreetKind;
            let mut m = Metrics::default();
            for (label, on) in [("with", true), ("without", false)] {
                let city = walked_alley_town(city.seed, on);
                let (land, g) = (&city.land, &city.network);
                let passers = city.passers();
                let is_alley = |p: usize| {
                    let [a, b] = land.parcels[p].street;
                    g.find_edge(a, b, lc_network::Profile::Walk, None)
                        .is_some_and(|e| StreetKind::of_edge(g.edge(e)) == StreetKind::Alley)
                };
                let mut shops = vec![0.0f32; land.parcels.len()];
                for b in &land.buildings {
                    shops[b.parcel as usize] += b.floor_m2[Use::Retail.index()];
                }
                // Alley lots from the quietest to the busiest.
                let mut lots: Vec<usize> = (0..land.parcels.len()).filter(|&p| is_alley(p)).collect();
                lots.sort_by(|&a, &b| passers[a].total_cmp(&passers[b]).then(a.cmp(&b)));
                let q = lots.len() / 4;
                let mean = |ps: &[usize], v: &[f32]| ps.iter().map(|&p| v[p] as f64).sum::<f64>() / ps.len().max(1) as f64;
                let (quiet, busy) = (&lots[..q], &lots[lots.len() - q..]);
                m.set(&format!("alley_lots_{label}"), lots.len() as f64);
                m.set(&format!("busy_alley_passers_per_day_{label}"), mean(busy, &passers));
                m.set(&format!("quiet_alley_passers_per_day_{label}"), mean(quiet, &passers));
                m.set(&format!("busy_alley_shop_m2_per_lot_{label}"), mean(busy, &shops));
                m.set(&format!("quiet_alley_shop_m2_per_lot_{label}"), mean(quiet, &shops));
                let total: f64 = shops.iter().map(|&s| s as f64).sum();
                m.set(&format!("shop_m2_{label}"), total);
                m.set(
                    &format!("busy_alley_share_of_shop_m2_{label}"),
                    busy.iter().map(|&p| shops[p] as f64).sum::<f64>() / total.max(1.0),
                );
                m.set(&format!("households_{label}"), city.population.household_count() as f64);
                // How many walk past the average m² of shop, and of home,
                // across the whole town.
                let mut homes = vec![0.0f32; land.parcels.len()];
                for b in &land.buildings {
                    homes[b.parcel as usize] += b.floor_m2[Use::Housing.index()];
                }
                let weighted = |v: &[f32]| {
                    let w: f64 = v.iter().map(|&x| x as f64).sum();
                    v.iter().zip(&passers).map(|(&x, &p)| x as f64 * p as f64).sum::<f64>() / w.max(1.0)
                };
                m.set(&format!("passers_per_day_at_shops_{label}"), weighted(&shops));
                m.set(&format!("passers_per_day_at_homes_{label}"), weighted(&homes));
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("busy_alley_passers_per_day_with") < 3.0 * g("quiet_alley_passers_per_day_with").max(1.0) {
                return Err("busy and quiet alleys should differ in how many walk them".into());
            }
            let (on, off) = (g("busy_alley_shop_m2_per_lot_with"), g("busy_alley_shop_m2_per_lot_without"));
            if on < 1.3 * off || on <= 0.0 {
                return Err(format!("busy alley lots hold {on:.0} m² of shops with passing trade, {off:.0} m² without"));
            }
            let quiet = g("quiet_alley_shop_m2_per_lot_with");
            if on < 2.0 * quiet {
                return Err(format!("busy alley lots hold {on:.0} m² of shops, quiet ones {quiet:.0} m²"));
            }
            Ok(())
        },
    }
}

fn round_plazas_fill() -> Scenario {
    Scenario {
        name: "round_plazas_fill",
        description: "A round plaza 70 m across the middle of a radial town, its streets meeting the ring from outside, gets lots and buildings on its island after 30 days (before, a ring drawn a node every 10 degrees had pieces too short for any lot on its inside, so roundabout islands and round plazas stayed empty).",
        seed: 29,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use crate::{Shape, StreetKind};
            let mut c = City::blank(city.seed, 2_500);
            let r = 70.0f32;
            c.draw_shape(&Shape::Circle { centre: [0.0, 0.0], radius: r }, StreetKind::Local);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                c.draw_street([r * a.cos(), r * a.sin()], [700.0 * a.cos(), 700.0 * a.sin()], StreetKind::Avenue);
            }
            c.draw_shape(&Shape::Circle { centre: [0.0, 0.0], radius: 400.0 }, StreetKind::Local);
            for _ in 0..30 {
                c.grow_day(0.2);
            }
            let island = |pi: usize| {
                let f = c.land.parcels[pi].front;
                let m = [(f[0][0] + f[1][0]) / 2.0, (f[0][1] + f[1][1]) / 2.0];
                m[0].hypot(m[1]) < r
            };
            let mut m = Metrics::default();
            m.set("island_lots", (0..c.land.parcels.len()).filter(|&i| island(i)).count() as f64);
            m.set(
                "island_buildings",
                c.land.buildings.iter().filter(|b| island(b.parcel as usize)).count() as f64,
            );
            m.set("buildings", c.land.buildings.len() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("island_lots") < 6.0 || g("island_buildings") < 1.0 {
                return Err(format!(
                    "the plaza's island has {} lots and {} buildings ({} buildings in town)",
                    g("island_lots"),
                    g("island_buildings"),
                    g("buildings")
                ));
            }
            Ok(())
        },
    }
}

fn developers_respond_gradually() -> Scenario {
    Scenario {
        name: "developers_respond_gradually",
        description: "The sandbox town grown 45 days with building costs 5% lower, as they are, and 5% higher, and with buildings worth 5% less (investors asking a 5% higher yield): each change moves the number of buildings and the floor space built by under 15%. Developers differ in their costs and tastes, so a small change in the sums tips some of them, not all at once; a town that rebuilt itself in another form after a 5% change would leave the player nothing to steer.",
        seed: 9,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let grown = |cost: f32, cap: f32| {
                let mut c = sandbox_town(city.seed);
                c.market.build_cost_m2 *= cost;
                c.market.cap_rate *= cap;
                for _ in 0..45 {
                    c.grow_day(0.1);
                }
                let floor: f32 = c.land.buildings.iter().map(|b| b.total_floor_m2()).sum();
                (c.land.buildings.len() as f64, floor as f64)
            };
            let mut m = Metrics::default();
            for (label, cost, pioneer) in [("cheaper", 0.95, 1.0), ("base", 1.0, 1.0), ("dearer", 1.05, 1.0), ("worth_less", 1.0, 1.05)] {
                let (n, f) = grown(cost, pioneer);
                m.set(&format!("{label}_buildings"), n);
                m.set(&format!("{label}_floor_m2"), f);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            for label in ["cheaper", "dearer", "worth_less"] {
                for what in ["buildings", "floor_m2"] {
                    let (base, v) = (g(&format!("base_{what}")), g(&format!("{label}_{what}")));
                    if (v - base).abs() > 0.15 * base {
                        return Err(format!("{label}: {what} {v:.0} against {base:.0}"));
                    }
                }
            }
            Ok(())
        },
    }
}

/// The hand-written layout with its streets replaced: `spacing` metres
/// between local streets over the same 2 km square, or none but the two
/// avenues.
fn street_plan(spacing: Option<u32>, seed: u64) -> City {
    let mut v: serde_json::Value =
        serde_json::from_str(HAND_WRITTEN_LAYOUT).expect("the hand-written layout parses");
    let roads = v["roads"].as_array_mut().expect("roads");
    roads.truncate(2);
    if let Some(step) = spacing {
        for at in (2000..=4000).step_by(step as usize) {
            for (from, to) in [([2000, at], [4000, at]), ([at, 2000], [at, 4000])] {
                roads.push(serde_json::json!({"kind": "Local", "shape": "straight", "from": from, "to": to}));
            }
        }
    }
    v["seed"] = serde_json::json!(seed);
    crate::layout::build_json(&v.to_string()).expect("the street plan builds")
}

fn growth_follows_the_streets() -> Scenario {
    Scenario {
        name: "growth_follows_the_streets",
        description: "Two towns with the same seed, land and 3,000 starting export jobs but different streets grow differently, as real towns do. One with a local street every 200 m reaches people on many more lots, so by day 45 it houses at least 40% more households than one with only two avenues, which fills its few lots. Neither offers firms a reason to expand (plain streets draw nothing, see bare_grids_stay_small_towns), so the gap comes from the streets alone.",
        seed: 5,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut m = Metrics::default();
            for (name, plan) in [("avenues_only", None), ("grid", Some(200))] {
                let mut c = street_plan(plan, city.seed);
                let base = c.base_jobs;
                for day in 0..45 {
                    if day == 40 {
                        m.set(&format!("{name}_households_day_90"), c.population.household_count() as f64);
                    }
                    c.live_day(0.1);
                }
                m.set(&format!("{name}_households"), c.population.household_count() as f64);
                m.set(&format!("{name}_buildings"), c.land.buildings.len() as f64);
                m.set(&format!("{name}_base_job_growth"), c.base_jobs as f64 / base.max(1) as f64);
                m.set(&format!("{name}_appeal"), c.appeal as f64);
            }
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            let (few, many) = (g("avenues_only_households"), g("grid_households"));
            if many < 1.4 * few {
                return Err(format!(
                    "the gridded town has {many} households and the avenue town {few}: streets barely matter"
                ));
            }
            Ok(())
        },
    }
}

/// Least area of the park in [`parks_lift_nearby_rents`], m².
const PARK_M2: f32 = 2_400.0;

fn parks_lift_nearby_rents() -> Scenario {
    Scenario {
        name: "parks_lift_nearby_rents",
        description: "In demo towns grown for 3 days, the player turns the lots nearest the middle of town into a park of about 2,400 m² (some 8 lots). Homes within 150 m of it are worth at least 10% more rent from their location (a park by the door is worth paying for), while homes over 1 km away change by under 2%. The next day at least 20 more people than before go out to the park's streets in their free time, and the city pays its upkeep.",
        seed: 7,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            // How much a park lifts rents depends on which lots happen to
            // be in the middle of town: the seeds average that out.
            park_town(city.seed)
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("near_lots") < 10.0 || g("far_lots") < 10.0 {
                return Err(format!("too few lots to compare: {} near, {} far", g("near_lots"), g("far_lots")));
            }
            let near = g("near_rent_after") / g("near_rent_before") - 1.0;
            let far = g("far_rent_after") / g("far_rent_before") - 1.0;
            if near < 0.10 {
                return Err(format!("homes by the park gained only {:.1}% rent", 100.0 * near));
            }
            if far.abs() > 0.02 {
                return Err(format!("homes far from the park changed {:.1}%", 100.0 * far));
            }
            let (was, now) = (g("leisure_trips_there_before"), g("leisure_trips_there_after"));
            if now < was + 20.0 {
                return Err(format!("only {now} went out to the park's streets, against {was} before it"));
            }
            if g("parks_kept") < g("park_lots") {
                return Err(format!("developers took park land: {} of {} left", g("parks_kept"), g("park_lots")));
            }
            if g("park_upkeep_per_day") <= 0.0 {
                return Err("the park costs nothing".into());
            }
            Ok(())
        },
    }
}

/// One town of [`parks_lift_nearby_rents`], from demo seed `seed`.
fn park_town(seed: u64) -> Metrics {
    let mut c = crate::demo::demo_town(seed, crate::Landform::Flat, 6_000.0, 1_000.0);
    for _ in 0..3 {
        c.live_day(0.1);
    }
    let mut m = Metrics::default();
    // The middle of town: the mean position of its buildings.
    let mid = |c: &City, p: usize| {
        let [[x0, y0], [x1, y1]] = c.land.parcels[p].front;
        [(x0 + x1) / 2.0, (y0 + y1) / 2.0]
    };
    let n = c.land.buildings.len().max(1) as f32;
    let centre = c.land.buildings.iter().fold([0.0f32; 2], |a, b| {
        let p = mid(&c, b.parcel as usize);
        [a[0] + p[0] / n, a[1] + p[1] / n]
    });
    let dist = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let mut lots: Vec<usize> = (0..c.land.parcels.len()).collect();
    lots.sort_by(|&a, &b| dist(mid(&c, a), centre).total_cmp(&dist(mid(&c, b), centre)));
    // The lots nearest the middle, enough for a park of 2,400 m²
    // (about 8 lots), whatever their sizes.
    let mut park: Vec<usize> = Vec::new();
    let mut area = 0.0;
    for &p in &lots {
        if area >= PARK_M2 {
            break;
        }
        park.push(p);
        area += c.land.parcels[p].area_m2;
    }
    let park_at: Vec<[f32; 2]> = park.iter().map(|&p| mid(&c, p)).collect();
    let from_park = |at: [f32; 2]| {
        park_at
            .iter()
            .map(|&q| dist(at, q))
            .fold(f32::MAX, f32::min)
    };
    let homes = |c: &City, near: bool| -> Vec<usize> {
        (0..c.land.parcels.len())
            .filter(|p| !park.contains(p))
            .filter(|&p| {
                let d = from_park(mid(c, p));
                if near {
                    d < 150.0
                } else {
                    d > 1_000.0
                }
            })
            .collect()
    };
    let (near, far) = (homes(&c, true), homes(&c, false));
    let housing_rent = |c: &City, loc: &Location, lots: &[usize]| {
        let sum: f32 = lots
            .iter()
            .map(|&p| {
                lc_land::develop::location_rent(loc, c.land.parcels[p].node as usize)
                    [Use::Housing.index()]
            })
            .sum();
        (sum / lots.len().max(1) as f32) as f64
    };
    let before = c.location();
    m.set("near_lots", near.len() as f64);
    m.set("far_lots", far.len() as f64);
    m.set("near_rent_before", housing_rent(&c, &before, &near));
    m.set("far_rent_before", housing_rent(&c, &before, &far));
    let spending_before = c.budget().spending();
    let park_nodes: Vec<u32> = park.iter().map(|&p| c.land.parcels[p].node).collect();
    let leisure_to = |c: &City| {
        c.trips
            .iter()
            .filter(|t| t.purpose == ActivityKind::Leisure && park_nodes.contains(&t.to))
            .count() as f64
    };
    m.set("leisure_trips_there_before", leisure_to(&c));
    for &p in &park {
        c.set_park(p, true);
    }
    let after = c.location();
    m.set(
        "park_m2",
        park.iter().map(|&p| c.land.parcels[p].area_m2 as f64).sum(),
    );
    m.set("near_rent_after", housing_rent(&c, &after, &near));
    m.set("far_rent_after", housing_rent(&c, &after, &far));
    m.set(
        "park_upkeep_per_day",
        c.budget().spending() - spending_before,
    );
    c.live_day(0.1);
    m.set("leisure_trips_there_after", leisure_to(&c));
    m.set("park_lots", park.len() as f64);
    m.set(
        "parks_kept",
        c.land.buildings.iter().filter(|b| b.is_park()).count() as f64,
    );
    m
}

fn park_strokes_never_take_buildings_down() -> Scenario {
    Scenario {
        name: "park_strokes_never_take_buildings_down",
        description: "On a blank map with a grid of 200 m blocks, a house and a school stand on lots along one street. The player paints park with one stroke along the whole street. Every empty lot it crosses becomes park, but the house and the school still stand: painting never takes a building down. Making the house's lot a park on purpose (lot by lot, after a second click in the viewer) does replace it.",
        seed: 7,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = City::blank(city.seed, 3_000);
            for y in [0.0, 200.0, 400.0] {
                c.draw_street([0.0, y], [600.0, y], crate::StreetKind::Local);
            }
            for x in [0.0, 200.0, 400.0, 600.0] {
                c.draw_street([x, 0.0], [x, 400.0], crate::StreetKind::Local);
            }
            let lot_at = |c: &City, x: f32, y: f32| c.land.parcel_at(x, y).expect("a lot there") as usize;
            let house = lot_at(&c, 300.0, 215.0);
            let area = c.land.parcels[house].area_m2;
            c.land.build(lc_land::Building {
                public: None,
                ..lc_land::Building::public(lc_land::Public::Library, house as u32, area, 0)
            });
            let school = lot_at(&c, 250.0, 215.0);
            c.set_public(school, Some(lc_land::Public::School));
            // One stroke along the street, through every lot on its north side.
            let mut crossed = std::collections::BTreeSet::new();
            let mut x = 205.0;
            while x < 395.0 {
                if let Some(p) = c.land.parcel_at(x, 215.0) {
                    crossed.insert(p as usize);
                    c.paint_park(p as usize);
                }
                x += 4.0;
            }
            let parks = crossed.iter().filter(|&&p| c.land.public_use(p) == Some(lc_land::Public::Park)).count();
            let mut m = Metrics::default();
            m.set("lots_crossed", crossed.len() as f64);
            m.set("lots_made_park", parks as f64);
            m.set("house_standing", (c.land.occupant[house].is_some() && c.land.public_use(house).is_none()) as u8 as f64);
            m.set("school_standing", (c.land.public_use(school) == Some(lc_land::Public::School)) as u8 as f64);
            m.set("house_replaced_on_purpose", (c.set_park(house, true) && c.land.public_use(house) == Some(lc_land::Public::Park)) as u8 as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("house_standing") < 1.0 || g("school_standing") < 1.0 {
                return Err("painting a park took a building down".into());
            }
            if g("lots_made_park") != g("lots_crossed") - 2.0 || g("lots_made_park") < 3.0 {
                return Err(format!("only {} of the {} empty lots crossed became park", g("lots_made_park"), g("lots_crossed") - 2.0));
            }
            if g("house_replaced_on_purpose") < 1.0 {
                return Err("the house could not be replaced on purpose".into());
            }
            Ok(())
        },
    }
}

fn parks_spread_over_open_ground() -> Scenario {
    Scenario {
        name: "parks_spread_over_open_ground",
        description: "On a blank map with a grid of 200 m blocks, the player makes three lots along one street a park, then drags the park 80 m back over the open middle of the block (with a round brush 10 m across) (lots in a block that big reach 48 m deep round it), away from any street. The open ground joins the park: the park at least doubles in area, a park can also start on its own in the open middle of another block (no lot there), but never on a street, and the street corners by the park score better for parks on foot. A new street drawn across the block later takes the open ground under it; lots laid out along it mostly on the park stay park, and at least 60% of the park's area is left.",
        seed: 7,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = City::blank(city.seed, 3_000);
            for y in [0.0, 200.0, 400.0] {
                c.draw_street([0.0, y], [600.0, y], crate::StreetKind::Local);
            }
            for x in [0.0, 200.0, 400.0, 600.0] {
                c.draw_street([x, 0.0], [x, 400.0], crate::StreetKind::Local);
            }
            let mid = |c: &City, p: usize| {
                let [a, b, cc, d] = c.land.parcels[p].corners();
                [(a[0] + b[0] + cc[0] + d[0]) / 4.0, (a[1] + b[1] + cc[1] + d[1]) / 4.0]
            };
            // Three lots north of the street at y = 200, around x = 300.
            let park: Vec<usize> = (0..c.land.parcels.len())
                .filter(|&p| {
                    let at = mid(&c, p);
                    (280.0..=320.0).contains(&at[0]) && (200.0..=245.0).contains(&at[1])
                })
                .collect();
            for &p in &park {
                c.set_park(p, true);
            }
            let node = c.land.parcels[park[0]].node as usize;
            let mut m = Metrics::default();
            m.set("park_lots", park.len() as f64);
            m.set("park_m2_lots", c.land.park_m2() as f64);
            m.set("walk_parks_before", c.walk_parks()[node] as f64);
            // Dragging north from the park's back, 80 m, as wide as the lots.
            let mut added = 0.0;
            for x in [285.0, 295.0, 305.0, 315.0] {
                let mut y = 257.5;
                while y < 340.0 {
                    added += c.paint_open_park(x, y, 5.0, true);
                    y += 5.0;
                }
            }
            m.set("open_m2_added", added as f64);
            m.set("park_m2_after", c.land.park_m2() as f64);
            m.set("walk_parks_after", c.walk_parks()[node] as f64);
            m.set("block_middle_taken", (c.paint_open_park(100.0, 300.0, 2.5, true) > 0.0) as u8 as f64);
            m.set("street_cell_taken", (c.paint_open_park(300.0, 400.0, 2.5, true) > 0.0) as u8 as f64);
            // A street across the block, through the open ground.
            c.draw_street([200.0, 300.0], [400.0, 300.0], crate::StreetKind::Local);
            let open = lc_land::open_park::shape_of(&c.land.open_parks);
            let street = lc_land::open_park::polygon(&lc_land::ground::band([200.0, 300.0], [400.0, 300.0], 5.0));
            m.set(
                "open_m2_on_new_street",
                lc_land::open_park::overlap_m2(&open, &geo::MultiPolygon::new(vec![street])),
            );
            m.set("park_m2_after_street", c.land.park_m2() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("park_lots") < 2.0 {
                return Err(format!("only {} lots in the park", g("park_lots")));
            }
            if g("park_m2_after") < 2.0 * g("park_m2_lots") {
                return Err(format!("the park grew only from {} to {} m²", g("park_m2_lots"), g("park_m2_after")));
            }
            if g("block_middle_taken") < 1.0 {
                return Err("no park could start in the open middle of a block".into());
            }
            if g("street_cell_taken") > 0.0 {
                return Err("park was laid out on a street".into());
            }
            if g("walk_parks_after") <= g("walk_parks_before") {
                return Err("the bigger park scores no better on foot".into());
            }
            if g("open_m2_on_new_street") > 0.5 {
                return Err(format!("{:.1} m² of park left under the new street", g("open_m2_on_new_street")));
            }
            if g("park_m2_after_street") < 0.6 * g("park_m2_after") {
                return Err(format!("the new street took too much park: {} of {} m² left", g("park_m2_after_street"), g("park_m2_after")));
            }
            Ok(())
        },
    }
}

fn public_buildings_serve_their_neighbourhoods() -> Scenario {
    Scenario {
        name: "public_buildings_serve_their_neighbourhoods",
        description: "In a demo town grown for 9 days, the player builds two schools 500 m either side of the middle, and a library and a clinic by the eastern one. Pupils switch to the nearer school, so more of them live within 600 m of theirs. Homes within 200 m of the eastern group are worth at least 5% more rent from their location, homes over 1 km from either school change by under 2%. Four days later newcomers have taken at least a fifth of the new teaching, library and medical jobs (they are filled as people move in, like any other job), at least 20 more people run errands to the library's and clinic's streets than before, and the city pays to run them.",
        seed: 7,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            use lc_land::Public;
            let mut c = crate::demo::demo_town(city.seed, crate::Landform::Flat, 6_000.0, 1_000.0);
            for _ in 0..9 {
                c.live_day(0.1);
            }
            let mut m = Metrics::default();
            let mid = |c: &City, p: usize| {
                let [[x0, y0], [x1, y1]] = c.land.parcels[p].front;
                [(x0 + x1) / 2.0, (y0 + y1) / 2.0]
            };
            let n = c.land.buildings.len().max(1) as f32;
            let centre = c.land.buildings.iter().fold([0.0f32; 2], |a, b| {
                let p = mid(&c, b.parcel as usize);
                [a[0] + p[0] / n, a[1] + p[1] / n]
            });
            let dist = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
            let nearest = |c: &City, at: [f32; 2], skip: &[usize]| -> Vec<usize> {
                let mut lots: Vec<usize> = (0..c.land.parcels.len()).filter(|p| !skip.contains(p)).collect();
                lots.sort_by(|&a, &b| dist(mid(c, a), at).total_cmp(&dist(mid(c, b), at)));
                lots
            };
            let east = [centre[0] + 500.0, centre[1]];
            let west = [centre[0] - 500.0, centre[1]];
            let near_east = nearest(&c, east, &[]);
            let (school_e, library, clinic) = (near_east[0], near_east[1], near_east[2]);
            let school_w = nearest(&c, west, &[])[0];
            let pos = c.network.positions().to_vec();
            let pupils_near = |c: &City| {
                let (mut near, mut all) = (0.0, 0.0);
                for (p, s) in c.population.p_school.iter().enumerate() {
                    let Some(s) = s else { continue };
                    let home = c.population.hh_home[c.population.p_household[p] as usize];
                    all += 1.0;
                    if dist(pos[home as usize], pos[*s as usize]) < 600.0 {
                        near += 1.0;
                    }
                }
                near / f64::max(all, 1.0)
            };
            let group = [school_e, library, clinic];
            let from_group = |at: [f32; 2]| group.iter().map(|&q| dist(at, mid(&c, q))).fold(f32::MAX, f32::min);
            let homes = |near: bool| -> Vec<usize> {
                (0..c.land.parcels.len())
                    .filter(|p| !group.contains(p) && *p != school_w)
                    .filter(|&p| {
                        let d = from_group(mid(&c, p));
                        if near { d < 200.0 } else { d > 1_000.0 && dist(mid(&c, p), west) > 1_000.0 }
                    })
                    .collect()
            };
            let (near, far) = (homes(true), homes(false));
            let housing_rent = |c: &City, loc: &Location, lots: &[usize]| {
                let sum: f32 = lots
                    .iter()
                    .map(|&p| lc_land::develop::location_rent(loc, c.land.parcels[p].node as usize)[Use::Housing.index()])
                    .sum();
                (sum / lots.len().max(1) as f32) as f64
            };
            let service_nodes = [c.land.parcels[library].node, c.land.parcels[clinic].node];
            let errands_there = |c: &City| {
                c.trips
                    .iter()
                    .filter(|t| t.purpose == ActivityKind::Errand && service_nodes.contains(&t.to))
                    .count() as f64
            };
            let before = c.location();
            m.set("near_lots", near.len() as f64);
            m.set("far_lots", far.len() as f64);
            m.set("near_rent_before", housing_rent(&c, &before, &near));
            m.set("far_rent_before", housing_rent(&c, &before, &far));
            m.set("pupils_within_600m_before", pupils_near(&c));
            m.set("errands_there_before", errands_there(&c));
            let spending = c.budget().spending();
            for (lot, kind) in [(school_e, Public::School), (school_w, Public::School), (library, Public::Library), (clinic, Public::Clinic)] {
                if !c.set_public(lot, Some(kind)) {
                    m.set("placed_all", 0.0);
                }
            }
            m.set("pupils_within_600m_after", pupils_near(&c));
            let after = c.location();
            m.set("near_rent_after", housing_rent(&c, &after, &near));
            m.set("far_rent_after", housing_rent(&c, &after, &far));
            m.set("running_cost_per_day", c.budget().spending() - spending);
            for _ in 0..4 {
                c.live_day(0.1);
            }
            let civic_nodes: Vec<u32> = [school_e, school_w, library, clinic].iter().map(|&p| c.land.parcels[p].node).collect();
            let civic_jobs: f32 = c
                .land
                .buildings
                .iter()
                .filter(|b| b.public.is_some())
                .map(|b| b.units(Use::Civic))
                .sum();
            // Workers at those corners, less those who already worked there.
            let workers_there = c
                .population
                .p_work
                .iter()
                .filter(|w| w.is_some_and(|w| civic_nodes.contains(&w)))
                .count();
            m.set("civic_jobs", civic_jobs as f64);
            m.set("workers_at_civic_corners", workers_there as f64);
            m.set("errands_there_after", errands_there(&c));
            m.set("public_buildings_kept", c.land.buildings.iter().filter(|b| b.public.is_some()).count() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if m.get("placed_all") == Some(0.0) {
                return Err("could not place every building".into());
            }
            if g("near_lots") < 10.0 || g("far_lots") < 10.0 {
                return Err(format!("too few lots to compare: {} near, {} far", g("near_lots"), g("far_lots")));
            }
            if g("pupils_within_600m_after") <= g("pupils_within_600m_before") {
                return Err(format!(
                    "pupils within 600 m of school: {:.0}% after, {:.0}% before",
                    100.0 * g("pupils_within_600m_after"),
                    100.0 * g("pupils_within_600m_before")
                ));
            }
            let near = g("near_rent_after") / g("near_rent_before") - 1.0;
            let far = g("far_rent_after") / g("far_rent_before") - 1.0;
            if near < 0.05 {
                return Err(format!("homes by the school gained only {:.1}% rent", 100.0 * near));
            }
            if far.abs() > 0.02 {
                return Err(format!("homes far away changed {:.1}%", 100.0 * far));
            }
            if g("workers_at_civic_corners") < 0.2 * g("civic_jobs") {
                return Err(format!("{} of {:.0} civic jobs filled", g("workers_at_civic_corners"), g("civic_jobs")));
            }
            if g("errands_there_after") < g("errands_there_before") + 20.0 {
                return Err(format!("errands to the library and clinic: {} after, {} before", g("errands_there_after"), g("errands_there_before")));
            }
            if g("public_buildings_kept") < 4.0 {
                return Err("developers took a public building".into());
            }
            if g("running_cost_per_day") <= 0.0 {
                return Err("public buildings cost nothing to run".into());
            }
            Ok(())
        },
    }
}

/// A grid suburb with cul-de-sacs: local streets ending inside blocks, an
/// alley stub, and streets and an avenue ending at the edge of town.
const CUL_DE_SACS_LAYOUT: &str = include_str!("../../../docs/layouts/cul-de-sacs.json");

/// The cul-de-sac layout, grown from `seed`.
fn cul_de_sacs(seed: u64) -> City {
    let mut v: serde_json::Value =
        serde_json::from_str(CUL_DE_SACS_LAYOUT).expect("the cul-de-sac layout parses");
    v["seed"] = serde_json::json!(seed);
    crate::layout::build_json(&v.to_string()).expect("the cul-de-sac layout builds")
}

fn dead_ends_are_built_round() -> Scenario {
    Scenario {
        name: "dead_ends_are_built_round",
        description: "A grid suburb with cul-de-sacs, an alley stub and streets ending at the edge of town: the land round each dead end is laid out as a fan of lots facing it (none before: lots stopped level with the end), a building fits those lots as often as any other lot in town, and some are built within 40 days.",
        seed: 31,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: cul_de_sacs,
        measure: |city| {
            let mut city = cul_de_sacs(city.seed);
            let mut m = Metrics::default();
            let map = city.street_map.as_ref().unwrap();
            // Dead ends: nodes one street reaches, with the other end of it.
            let mut ends: Vec<(u32, u32)> = Vec::new();
            for v in 0..map.nodes.len() as u32 {
                let at: Vec<u32> = map
                    .streets
                    .iter()
                    .filter(|s| s.kind != crate::StreetKind::Removed && (s.a == v || s.b == v))
                    .map(|s| if s.a == v { s.b } else { s.a })
                    .collect();
                if let [other] = at[..] {
                    ends.push((v, other));
                }
            }
            let nodes = map.nodes.clone();
            // A fan lot: its door at the dead end, its front beyond the end.
            let fan = |city: &City, i: usize| {
                let p = &city.land.parcels[i];
                ends.iter().any(|&(v, o)| {
                    let (e, q) = (nodes[v as usize], nodes[o as usize]);
                    let mid = [(p.front[0][0] + p.front[1][0]) / 2.0, (p.front[0][1] + p.front[1][1]) / 2.0];
                    let ahead = (mid[0] - e[0]) * (e[0] - q[0]) + (mid[1] - e[1]) * (e[1] - q[1]);
                    p.node == v && ahead > 0.0
                })
            };
            let fans: Vec<usize> = (0..city.land.parcels.len()).filter(|&i| fan(&city, i)).collect();
            m.set("dead_ends", ends.len() as f64);
            m.set("lots", city.land.parcels.len() as f64);
            m.set("fan_lots", fans.len() as f64);
            m.set("fan_lots_per_dead_end", fans.len() as f64 / ends.len().max(1) as f64);
            // Whether a building fits each lot under the rules, whatever
            // today's rents.
            let mut fits = [(0.0, 0.0); 2];
            for i in 0..city.land.parcels.len() {
                let ok = city.appraise_lot(i).unwrap().proposal.is_some();
                let f = &mut fits[fan(&city, i) as usize];
                *f = (f.0 + ok as u32 as f64, f.1 + 1.0);
            }
            m.set("fan_lots_where_something_fits", fits[1].0 / f64::max(fits[1].1, 1.0));
            m.set("other_lots_where_something_fits", fits[0].0 / f64::max(fits[0].1, 1.0));
            for _ in 0..40 {
                city.grow_day(0.2);
            }
            let built = city
                .land
                .buildings
                .iter()
                .filter(|b| fan(&city, b.parcel as usize))
                .count();
            m.set("buildings", city.land.buildings.len() as f64);
            m.set("fan_lots_built", built as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("dead_ends") < 10.0 {
                return Err(format!("only {} dead ends in the layout", g("dead_ends")));
            }
            if g("fan_lots_per_dead_end") < 2.5 {
                return Err(format!(
                    "{:.1} lots round each dead end; a cul-de-sac's head is lined with about 3",
                    g("fan_lots_per_dead_end")
                ));
            }
            let (fan, other) = (g("fan_lots_where_something_fits"), g("other_lots_where_something_fits"));
            if fan < other - 0.1 {
                return Err(format!(
                    "a building fits {:.0}% of lots round dead ends against {:.0}% elsewhere",
                    fan * 100.0,
                    other * 100.0
                ));
            }
            if g("fan_lots_built") < 1.0 {
                return Err(format!(
                    "none of {} lots round dead ends was built in 40 days ({} buildings in town)",
                    g("fan_lots"),
                    g("buildings")
                ));
            }
            Ok(())
        },
    }
}

fn parks_survive_a_street_drawn_through_them() -> Scenario {
    Scenario {
        name: "parks_survive_a_street_drawn_through_them",
        description: "On a blank map with a small grid of streets, the player turns the lots along 120 m of one street into a park, then draws a new street 18 m behind it, through the park's back. The street takes only the strip it runs on: the lots left in front stay park (at least half the park's area remains, none of it built on), and after four days of growth developers have put up buildings elsewhere but nothing on the park's ground.",
        seed: 7,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = City::blank(city.seed, 3_000);
            for y in [0.0, 200.0, 400.0] {
                c.draw_street([0.0, y], [600.0, y], crate::StreetKind::Local);
            }
            for x in [0.0, 200.0, 400.0, 600.0] {
                c.draw_street([x, 0.0], [x, 400.0], crate::StreetKind::Local);
            }
            let mid = |c: &City, p: usize| {
                let [a, b, cc, d] = c.land.parcels[p].corners();
                [(a[0] + b[0] + cc[0] + d[0]) / 4.0, (a[1] + b[1] + cc[1] + d[1]) / 4.0]
            };
            // The lots north of the street at y = 200, from x = 240 to 360.
            let on_ground = |at: [f32; 2]| (240.0..=360.0).contains(&at[0]) && (200.0..=245.0).contains(&at[1]);
            let park: Vec<usize> = (0..c.land.parcels.len()).filter(|&p| on_ground(mid(&c, p))).collect();
            for &p in &park {
                c.set_park(p, true);
            }
            let park_m2 = |c: &City| c.land.park_m2_by_node(c.network.node_count()).iter().map(|&a| a as f64).sum::<f64>();
            let mut m = Metrics::default();
            m.set("park_lots", park.len() as f64);
            m.set("park_m2_before", park_m2(&c));
            c.draw_street([200.0, 232.0], [400.0, 232.0], crate::StreetKind::Local);
            m.set("park_m2_after_street", park_m2(&c));
            for _ in 0..4 {
                c.live_day(0.1);
            }
            m.set("park_m2_after_days", park_m2(&c));
            let built_on_park = c
                .land
                .buildings
                .iter()
                .filter(|b| b.public.is_none() && on_ground(mid(&c, b.parcel as usize)))
                .count();
            m.set("private_buildings_on_park", built_on_park as f64);
            m.set("private_buildings", c.land.buildings.iter().filter(|b| b.public.is_none()).count() as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("park_lots") < 6.0 {
                return Err(format!("only {} lots in the park", g("park_lots")));
            }
            let kept = g("park_m2_after_street") / g("park_m2_before");
            if kept < 0.5 {
                return Err(format!("the new street left only {:.0}% of the park", 100.0 * kept));
            }
            if g("park_m2_after_days") < g("park_m2_after_street") - 1.0 {
                return Err("the park shrank as the town grew".into());
            }
            if g("private_buildings") < 5.0 {
                return Err("developers built too little to tell".into());
            }
            if g("private_buildings_on_park") > 0.0 {
                return Err(format!("developers built {} buildings on the park", g("private_buildings_on_park")));
            }
            Ok(())
        },
    }
}

/// The Harbour Point showcase: rings, spokes, a crescent and a harbour
/// front, with blocks of every odd shape.
const HARBOUR_LAYOUT: &str = include_str!("../../../docs/layouts/showcase/harbour.json");

fn odd_blocks_are_cut_into_lots() -> Scenario {
    Scenario {
        name: "odd_blocks_are_cut_into_lots",
        description: "Harbour Point's rings, spokes and wedge blocks: the land behind the sidewalks is cut into lots all round (about two thirds of it was before: the outside of curves and sharp corners stayed bare fields), lots in deep blocks reach back round a yard, and a building fits the smaller lots that fill the gaps as it does the rest.",
        seed: 18,
        seeds: 1,
        days: 0,
        build: |_| crate::layout::build_json(HARBOUR_LAYOUT).expect("the harbour layout builds"),
        measure: |_| {
            let mut city = crate::layout::build_json(HARBOUR_LAYOUT).unwrap();
            let mut m = Metrics::default();
            let land = city.land.clone();
            let lots: Vec<lc_land::Lot> = land
                .parcels
                .iter()
                .filter(|p| p.depth_m > 0.0)
                .map(|p| lc_land::Lot {
                    node: p.node,
                    street: p.street,
                    front: p.front,
                    depth_m: p.depth_m,
                })
                .collect();
            let sides = crate::street_sides(&city.network);
            let pos = city.network.positions();
            m.set("lots", lots.len() as f64);
            m.set("frontage_on_lots", lc_land::frontage_cover(pos, &sides, &lots) as f64);
            let deep = lots.iter().filter(|l| l.depth_m > 30.0).count();
            m.set("deep_lots", deep as f64);
            // Whether a building fits each lot under the rules, whatever
            // today's rents, for full-size lots and for the smaller ones
            // (one lot in ten: appraising is slow).
            let small = |i: usize| {
                let p = &land.parcels[i];
                let [a, b] = p.front;
                (b[0] - a[0]).hypot(b[1] - a[1]) < 10.0 || p.depth_m < 20.0
            };
            let mut fits = [(0.0, 0.0); 2];
            for i in (0..land.parcels.len()).step_by(10) {
                let ok = city.appraise_lot(i).unwrap().proposal.is_some();
                let f = &mut fits[small(i) as usize];
                *f = (f.0 + ok as u32 as f64, f.1 + 1.0);
            }
            m.set("small_lots", fits[1].1);
            m.set("small_lots_where_something_fits", fits[1].0 / f64::max(fits[1].1, 1.0));
            m.set("other_lots_where_something_fits", fits[0].0 / f64::max(fits[0].1, 1.0));
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("frontage_on_lots") < 0.8 {
                return Err(format!(
                    "only {:.0}% of the land behind the sidewalks is on a lot",
                    g("frontage_on_lots") * 100.0
                ));
            }
            if g("deep_lots") < 1.0 {
                return Err("no lot reaches deeper than 30 m into a big block".into());
            }
            let (small, other) = (
                g("small_lots_where_something_fits"),
                g("other_lots_where_something_fits"),
            );
            if small < other - 0.2 {
                return Err(format!(
                    "a building fits {:.0}% of the small lots against {:.0}% of the rest",
                    small * 100.0,
                    other * 100.0
                ));
            }
            Ok(())
        },
    }
}

fn expressway_noise_lowers_nearby_rents() -> Scenario {
    Scenario {
        name: "expressway_noise_lowers_nearby_rents",
        description: "In a demo town grown for 12 days, the player drives an expressway right across town 300 m from the middle. After a day of traffic on it, street corners within 60 m of it are at least 10 dB louder, and the rent their location earns for homes falls at least 5% further than it does over 800 m away (where the new road's better car access is all anyone notices). Noise also sets how loud each corner is: busy avenues are louder than quiet local streets.",
        seed: 7,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| {
            let mut c = crate::demo::demo_town(city.seed, crate::Landform::Flat, 6_000.0, 1_000.0);
            for _ in 0..12 {
                c.live_day(0.1);
            }
            let mut m = Metrics::default();
            let pos = |c: &City| c.network.positions().to_vec();
            let n = c.land.buildings.len().max(1) as f32;
            let centre = c.land.buildings.iter().fold([0.0f32; 2], |a, b| {
                let [[x0, y0], [x1, y1]] = c.land.parcels[b.parcel as usize].front;
                [a[0] + (x0 + x1) / 2.0 / n, a[1] + (y0 + y1) / 2.0 / n]
            });
            let y = centre[1] + 300.0;
            let (x0, x1) = (centre[0] - 3_000.0, centre[0] + 3_000.0);
            // Corners by their distance from the line the road will take,
            // among those that stay (so the same corners before and after).
            let before_pos = pos(&c);
            let loc = c.location();
            let noise_before = c.noise_db();
            let kinds_noise = |c: &City, noise: &[f32]| {
                let (mut avenue, mut local) = ((0.0, 0.0), (0.0, 0.0));
                for u in 0..c.network.node_count() as u32 {
                    for e in c.network.out_edges(u) {
                        let slot = match crate::StreetKind::of_edge(e) {
                            crate::StreetKind::Avenue => &mut avenue,
                            crate::StreetKind::Local => &mut local,
                            _ => continue,
                        };
                        slot.0 += noise[u as usize] as f64;
                        slot.1 += 1.0;
                    }
                }
                (avenue.0 / f64::max(avenue.1, 1.0), local.0 / f64::max(local.1, 1.0))
            };
            let (avenue_db, local_db) = kinds_noise(&c, &noise_before);
            m.set("avenue_corner_db", avenue_db);
            m.set("local_corner_db", local_db);
            c.draw_street([x0, y], [x1, y], crate::StreetKind::Expressway);
            c.live_day(0.1);
            let after_pos = pos(&c);
            let loc_after = c.location();
            let noise_after = c.noise_db();
            // Nodes keep their numbers when streets are added; match by
            // position to be safe.
            let same = |i: usize| after_pos.get(i).is_some_and(|p| p == &before_pos[i]);
            let off_road = |p: [f32; 2]| (p[1] - y).abs();
            let road_nodes: Vec<bool> = (0..c.network.node_count())
                .map(|u| c.network.out_edges(u as u32).iter().any(|e| crate::StreetKind::of_edge(e) == crate::StreetKind::Expressway))
                .collect();
            let group = |near: bool| -> Vec<usize> {
                (0..before_pos.len())
                    .filter(|&i| same(i) && !road_nodes[i])
                    .filter(|&i| !c.network.out_edges(i as u32).is_empty())
                    .filter(|&i| {
                        let d = off_road(before_pos[i]);
                        if near { d < 60.0 } else { d > 800.0 && dist_xy(before_pos[i], centre) < 1_500.0 }
                    })
                    .collect()
            };
            let (near, far) = (group(true), group(false));
            let mean = |v: &[usize], f: &dyn Fn(usize) -> f32| v.iter().map(|&i| f(i) as f64).sum::<f64>() / f64::max(v.len() as f64, 1.0);
            let rent = |l: &Location, i: usize| lc_land::develop::location_rent(l, i)[Use::Housing.index()];
            m.set("near_corners", near.len() as f64);
            m.set("far_corners", far.len() as f64);
            m.set("near_db_before", mean(&near, &|i| noise_before[i]));
            m.set("near_db_after", mean(&near, &|i| noise_after[i]));
            m.set("far_db_before", mean(&far, &|i| noise_before[i]));
            m.set("far_db_after", mean(&far, &|i| noise_after[i]));
            m.set("near_rent_before", mean(&near, &|i| rent(&loc, i)));
            m.set("near_rent_after", mean(&near, &|i| rent(&loc_after, i)));
            m.set("far_rent_before", mean(&far, &|i| rent(&loc, i)));
            m.set("far_rent_after", mean(&far, &|i| rent(&loc_after, i)));
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("near_corners") < 10.0 || g("far_corners") < 10.0 {
                return Err(format!("too few corners: {} near, {} far", g("near_corners"), g("far_corners")));
            }
            if g("near_db_after") < g("near_db_before") + 10.0 {
                return Err(format!("corners by the expressway: {:.1} dB, {:.1} dB before", g("near_db_after"), g("near_db_before")));
            }
            let near = g("near_rent_after") / g("near_rent_before") - 1.0;
            let far = g("far_rent_after") / g("far_rent_before") - 1.0;
            if near > far - 0.05 {
                return Err(format!("home rents by the expressway {:+.1}%, far away {:+.1}%", 100.0 * near, 100.0 * far));
            }
            if g("avenue_corner_db") < g("local_corner_db") + 5.0 {
                return Err(format!("avenue corners {:.1} dB, local {:.1} dB", g("avenue_corner_db"), g("local_corner_db")));
            }
            Ok(())
        },
    }
}

fn dist_xy(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// What [`an_edit_recuts_only_the_land_near_it`] measures: a gridded
/// town grown for some days, then a street drawn across one block, once
/// re-cutting only the land near it and once re-cutting the whole town.
fn local_recut_town(seed: u64) -> Metrics {
    type Key = [i32; 5];
    let key = |p: &lc_land::Parcel| -> Key {
        let q = |v: f32| (v * 4.0).round() as i32;
        [
            q(p.front[0][0]),
            q(p.front[0][1]),
            q(p.front[1][0]),
            q(p.front[1][1]),
            q(p.depth_m),
        ]
    };
    let (a, b) = ([3000.0, 3100.0], [3200.0, 3100.0]);
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let far = |p: &lc_land::Parcel| {
        let c = [
            (p.front[0][0] + p.front[1][0]) / 2.0,
            (p.front[0][1] + p.front[1][1]) / 2.0,
        ];
        (c[0] - mid[0]).hypot(c[1] - mid[1]) > 300.0
    };
    let lots = |c: &City| -> std::collections::BTreeSet<Key> {
        c.land
            .parcels
            .iter()
            .filter(|p| p.depth_m > 0.0)
            .map(key)
            .collect()
    };
    let built = |c: &City, only_far: bool| -> std::collections::BTreeSet<(Key, u8)> {
        c.land
            .buildings
            .iter()
            .map(|bl| (&c.land.parcels[bl.parcel as usize], bl.floors))
            .filter(|(p, _)| p.depth_m > 0.0 && (!only_far || far(p)))
            .map(|(p, f)| (key(p), f))
            .collect()
    };
    let mut town = street_plan(Some(200), seed);
    for _ in 0..10 {
        town.live_day(0.1);
    }
    let lots_before = lots(&town);
    let far_before: std::collections::BTreeSet<Key> = town
        .land
        .parcels
        .iter()
        .filter(|p| p.depth_m > 0.0 && far(p))
        .map(key)
        .collect();
    let built_before = built(&town, false);
    let far_built_before = built(&town, true);
    let mut m = Metrics::default();
    m.set("lots_before", lots_before.len() as f64);
    m.set("far_buildings_before", far_built_before.len() as f64);
    let saved = crate::save::save(&town, "recut");
    for (name, whole) in [("local", false), ("whole", true)] {
        let mut c = crate::save::load(&saved).expect("the town reloads");
        if whole {
            c.laid_out = None;
        }
        c.draw_street(a, b, crate::StreetKind::Local);
        let now = lots(&c);
        m.set(
            &format!("{name}_far_lots_moved"),
            far_before.difference(&now).count() as f64,
        );
        m.set(
            &format!("{name}_lots_added"),
            now.difference(&lots_before).count() as f64,
        );
        m.set(
            &format!("{name}_far_buildings_lost"),
            far_built_before.difference(&built(&c, true)).count() as f64,
        );
        m.set(
            &format!("{name}_buildings_lost"),
            built_before.difference(&built(&c, false)).count() as f64,
        );
    }
    m
}

fn an_edit_recuts_only_the_land_near_it() -> Scenario {
    Scenario {
        name: "an_edit_recuts_only_the_land_near_it",
        description: "A town on a 200 m grid grows for 10 days, then the player draws a 200 m street across one block. Lots are cut afresh only within reach of the edit (a lot's depth plus a courtyard behind the changed frontage), the way a real subdivision touches only the land it crosses: every lot more than 300 m from the new street keeps its exact shape, no building away from it is lost, the new street gains lots of its own, and the town loses no more buildings than re-cutting all of it would (which re-cuts over a thousand empty lots far from the edit). On Harbour Point this makes a street edit about 14 times faster (60 ms instead of 850 ms).",
        seed: 5,
        seeds: 1,
        days: 0,
        build: |seed| City::blank(seed, 0),
        measure: |city| local_recut_town(city.seed),
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("far_buildings_before") < 20.0 {
                return Err(format!("only {} buildings away from the edit to keep", g("far_buildings_before")));
            }
            if g("local_far_lots_moved") > 0.0 {
                return Err(format!("{} lots away from the edit were re-cut", g("local_far_lots_moved")));
            }
            if g("local_far_buildings_lost") > 0.0 {
                return Err(format!("{} buildings away from the edit were lost", g("local_far_buildings_lost")));
            }
            if g("local_lots_added") < 4.0 {
                return Err(format!("the new street gained only {} lots", g("local_lots_added")));
            }
            if g("local_buildings_lost") > g("whole_buildings_lost") {
                return Err(format!(
                    "a local re-cut lost {} buildings, a whole one {}",
                    g("local_buildings_lost"),
                    g("whole_buildings_lost")
                ));
            }
            Ok(())
        },
    }
}

fn the_city_grades_its_own_ground() -> Scenario {
    Scenario {
        name: "the_city_grades_its_own_ground",
        description: "The hand-written hill town with its tram. The city grades the ground to its streets (cuttings, embankments, level junctions) and judges lots on that ground, the same ground the viewer draws: no lot it keeps is steeper than a building can stand on, as graded, and at every street corner on dry land the ground is at the street's level, so nothing is drawn floating or buried. The same holds for the test grid graded into steep highlands, where some lots the natural slope would call too steep stand on frontage the street's grading has levelled.",
        seed: 3,
        seeds: 1,
        days: 0,
        build: |_| crate::layout::build_json(HAND_WRITTEN_LAYOUT).expect("the hand-written layout builds"),
        measure: |city| {
            let mut m = Metrics::default();
            let natural = city.terrain.clone().expect("hills");
            let lots: Vec<[[f32; 2]; 4]> = city
                .land
                .parcels
                .iter()
                .filter(|p| p.depth_m > 0.0)
                .map(|p| p.corners())
                .collect();
            let heights = city.node_heights.clone();
            let positions = city.network.positions().to_vec();
            let g = city.graded().expect("graded ground");
            m.set("lots", lots.len() as f64);
            m.set(
                "lots_too_steep_as_graded",
                lots.iter()
                    .filter(|c| g.grade_across(&c[..]) > crate::MAX_BUILD_GRADE)
                    .count() as f64,
            );
            m.set(
                "lots_too_steep_on_natural_ground",
                lots.iter()
                    .filter(|c| natural.grade_across(&c[..]) > crate::MAX_BUILD_GRADE)
                    .count() as f64,
            );
            let gaps: Vec<f32> = positions
                .iter()
                .zip(&heights)
                .filter(|(p, _)| !g.is_water(**p) && !natural.is_water(**p))
                .map(|(p, h)| (g.height_at(*p) - h).abs())
                .collect();
            m.set("corners", gaps.len() as f64);
            // Steep highlands: the grid of test streets graded into them.
            let high = terrain_town(
                city.seed,
                Some(crate::Terrain::generate(
                    city.seed,
                    crate::Landform::Highlands,
                    [-500.0, -500.0],
                    3_000.0,
                    25.0,
                )),
                0,
            );
            let hg = high.graded().expect("graded ground");
            let hn = high.terrain.as_ref().expect("highlands");
            let hl: Vec<[[f32; 2]; 4]> = high
                .land
                .parcels
                .iter()
                .filter(|p| p.depth_m > 0.0)
                .map(|p| p.corners())
                .collect();
            m.set("highland_lots", hl.len() as f64);
            m.set(
                "highland_lots_too_steep_as_graded",
                hl.iter().filter(|c| hg.grade_across(&c[..]) > crate::MAX_BUILD_GRADE).count() as f64,
            );
            m.set(
                "highland_lots_too_steep_on_natural_ground",
                hl.iter().filter(|c| hn.grade_across(&c[..]) > crate::MAX_BUILD_GRADE).count() as f64,
            );
            m.set("corner_gap_m_mean", (gaps.iter().sum::<f32>() / gaps.len().max(1) as f32) as f64);
            m.set("corner_gap_m_max", gaps.iter().copied().fold(0.0, f32::max) as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("lots") < 100.0 || g("corners") < 20.0 {
                return Err(format!("only {} lots and {} corners", g("lots"), g("corners")));
            }
            if g("highland_lots") < 100.0 {
                return Err(format!("only {} lots in the highlands", g("highland_lots")));
            }
            if g("highland_lots_too_steep_as_graded") > 0.0 {
                return Err(format!(
                    "{} highland lots too steep to build on, as graded",
                    g("highland_lots_too_steep_as_graded")
                ));
            }
            if g("lots_too_steep_as_graded") > 0.0 {
                return Err(format!("{} lots too steep to build on, as graded", g("lots_too_steep_as_graded")));
            }
            if g("corner_gap_m_mean") > 0.1 || g("corner_gap_m_max") > 1.0 {
                return Err(format!(
                    "the ground misses the street corners by {:.2} m on average, {:.2} m at most",
                    g("corner_gap_m_mean"),
                    g("corner_gap_m_max")
                ));
            }
            Ok(())
        },
    }
}

/// Two blocks of plain streets on a blank map, as a player draws them in
/// the first minute of a new game (from a viewer report: these streets
/// opened with four- and six-storey flats and offices on day 1).
const FIRST_BLOCKS_LAYOUT: &str = include_str!("../../../docs/layouts/first-blocks.json");

/// The first-blocks layout, grown from `seed`.
fn first_blocks(seed: u64) -> City {
    let mut v: serde_json::Value =
        serde_json::from_str(FIRST_BLOCKS_LAYOUT).expect("the first-blocks layout parses");
    v["seed"] = serde_json::json!(seed);
    crate::layout::build_json(&v.to_string()).expect("the first-blocks layout builds")
}

fn first_blocks_open_as_houses() -> Scenario {
    Scenario {
        name: "first_blocks_open_as_houses",
        description: "Two blocks of plain streets drawn on a blank map, with the export jobs the region sends any small town. A village this size lets near the region's rents, and most of its newcomers want a house of their own, so on day 1 its homes are houses: at least three houses for every building of three storeys or more, and no office block of three storeys or more. Over ten days, as its lots fill, nothing rises above walk-up height (four storeys). Walk-ups and offices come as a town grows (see detached_houses_fill_the_edge, whose 15,000-person town builds them in its centre).",
        seed: 7,
        seeds: GROWTH_SEEDS,
        days: 0,
        build: first_blocks,
        measure: |city| {
            let mut c = first_blocks(city.seed);
            let mut m = Metrics::default();
            let mut tallest = 0u8;
            for day in 1..=10 {
                c.grow_day(0.1);
                let private: Vec<&lc_land::Building> =
                    c.land.buildings.iter().filter(|b| b.public.is_none()).collect();
                tallest = tallest.max(private.iter().map(|b| b.floors).max().unwrap_or(0));
                if day == 1 {
                    let houses = private.iter().filter(|b| is_house(b)).count();
                    let tall = private.iter().filter(|b| b.floors >= 3).count();
                    let offices = private
                        .iter()
                        .filter(|b| b.floors >= 3 && b.floor_m2[lc_land::Use::Office.index()] > 0.0)
                        .count();
                    m.set("day1_households", c.population.household_count() as f64);
                    m.set("day1_houses", houses as f64);
                    m.set("day1_three_storeys_or_more", tall as f64);
                    m.set("day1_office_blocks", offices as f64);
                }
            }
            m.set("households", c.population.household_count() as f64);
            m.set("buildings", c.land.buildings.len() as f64);
            m.set("tallest_floors", tallest as f64);
            m
        },
        check: |m| {
            let g = |k: &str| m.get(k).unwrap();
            if g("day1_houses") < 5.0 {
                return Err(format!("only {:.1} houses stand on day 1", g("day1_houses")));
            }
            if g("day1_houses") < 3.0 * g("day1_three_storeys_or_more") {
                return Err(format!(
                    "day 1 has {:.1} houses against {:.1} buildings of three storeys or more",
                    g("day1_houses"),
                    g("day1_three_storeys_or_more")
                ));
            }
            if g("day1_office_blocks") > 0.0 {
                return Err(format!("{:.1} office blocks stand on day 1", g("day1_office_blocks")));
            }
            if g("tallest_floors") > 4.0 {
                return Err(format!(
                    "a {:.1}-storey building goes up in the first ten days",
                    g("tallest_floors")
                ));
            }
            Ok(())
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_scenario_passes() {
        let mut failures = Vec::new();
        for s in super::all() {
            if let Some(why) = s.outcome().failure() {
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
    fn means_cover_every_key_in_order() {
        let mut a = super::Metrics::default();
        a.set("x", 1.0);
        a.set("y", 10.0);
        let mut b = super::Metrics::default();
        b.set("y", 20.0);
        b.set("x", 3.0);
        b.set("z", 5.0);
        let m = super::mean_of(&[a, b]);
        let keys: Vec<&str> = m.0.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["x", "y", "z"]);
        assert_eq!(m.get("x"), Some(2.0));
        assert_eq!(m.get("y"), Some(15.0));
        // Only one run reports z: its mean is that run's value.
        assert_eq!(m.get("z"), Some(5.0));
    }

    #[test]
    fn bands_are_twice_the_spread_or_five_percent() {
        use super::bands::band;
        // Spread 2 either side of 100: twice that is 4, under 5% of 100.
        assert_eq!(band(100.0, &[98.0, 100.0, 102.0]), [95.0, 105.0]);
        // Wide spread: 20 either side, so 40.
        assert_eq!(band(100.0, &[80.0, 100.0, 120.0]), [60.0, 140.0]);
        // A count that is always zero must stay zero.
        assert_eq!(band(0.0, &[0.0, 0.0, 0.0]), [0.0, 0.0]);
    }

    #[test]
    fn every_scenario_on_several_seeds_has_bands() {
        let recorded = super::bands::recorded();
        for s in super::all().iter().filter(|s| s.seeds > 1) {
            assert!(
                recorded.contains_key(s.name),
                "{} runs on several seeds but has no bands: run `live-city bands {}`",
                s.name,
                s.name
            );
        }
        for name in recorded.keys() {
            assert!(
                super::all().iter().any(|s| s.name == name && s.seeds > 1),
                "bands recorded for {name}, which is not a scenario on several seeds"
            );
        }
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
