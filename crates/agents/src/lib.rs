//! Citizens, households and their daily activity chains.
//!
//! Storage is data-oriented: households and persons live in flat column
//! vectors indexed by `HouseholdId` / `PersonId`, so a city of 100k+ people
//! fits in a few megabytes and is cheap to iterate.
//!
//! This module decides *what* people want to do each day and *where* fixed
//! activities happen (home, work, school). Where flexible activities happen
//! (shopping, leisure, third spaces) and how people travel are decided by
//! destination and mode choice, which reads these plans.

pub mod choice;
pub mod life;
pub mod plan;
pub mod population;

pub use choice::{plan_trips, ChoiceParams, Network, Opportunities, StopAccess, TravelMode, Trip};
pub use plan::{Activity, ActivityKind, DayPlan};
pub use population::{
    cars_for, generate, Education, Household, Person, Population, PopulationSpec, Role,
};
