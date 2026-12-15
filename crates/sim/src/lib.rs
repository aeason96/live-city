//! The simulation facade: owns the whole city state, advances time, and
//! exposes the scenario harness used by tests, the CLI runner and CI.

pub mod scenario;

use lc_agents::{ChoiceParams, Network, Opportunities, Population, StopAccess, Trip};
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
    pub opportunities: Opportunities,
    pub choice: ChoiceParams,
    /// Trips planned for the current day.
    pub trips: Vec<Trip>,
}

impl City {
    pub fn new(seed: u64, network: Graph) -> City {
        City {
            seed,
            now: 0,
            network,
            timetable: Timetable::default(),
            population: Population::default(),
            opportunities: Opportunities::default(),
            choice: ChoiceParams::default(),
            trips: Vec::new(),
        }
    }

    /// Plans today's trips: destinations for flexible activities and a
    /// mode for every tour. Routers are rebuilt so that network, timetable
    /// and policy changes made since yesterday take effect.
    pub fn plan_trips(&mut self) {
        let walk = ContractionHierarchy::build(&self.network, Profile::Walk);
        let bike = ContractionHierarchy::build(&self.network, Profile::Bike);
        let car = ContractionHierarchy::build(&self.network, Profile::Car);
        let access = StopAccess::build(
            &self.network,
            &self.timetable,
            self.choice.max_access_walk_ms,
        );
        let net = Network {
            walk: &walk,
            bike: &bike,
            car: &car,
            timetable: &self.timetable,
            access: &access,
        };
        let day_seed = self.seed ^ self.day().wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.trips = lc_agents::plan_trips(
            &mut self.population,
            &self.opportunities,
            &net,
            &self.choice,
            day_seed,
        );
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
