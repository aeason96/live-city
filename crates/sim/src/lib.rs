//! The simulation facade: owns the whole city state, advances time, and
//! exposes the scenario harness used by tests, the CLI runner and CI.

pub mod access;
pub mod demo;
pub mod editor;
pub mod foot;
pub mod ground;
pub mod layout;
pub mod limits;
pub mod noise;
pub mod save;
pub mod scenario;
pub mod showcase;
pub mod station_site;

pub use editor::{LineSpec, Station};
pub use lc_network::curve::Shape;
pub use lc_network::graded::GradedGround;
pub use lc_network::streetmap::{StreetKind, StreetMap};
pub use lc_network::terrain::{Landform, Terrain};

use lc_agents::{ChoiceParams, Network, Opportunities, Population, StopAccess, Trip};
use lc_economy::{BudgetInputs, Costs, DailyBudget, Policies};
use lc_land::{BuildRules, Building, Land, Location, Market, Public, RoundReport, Use};
use lc_movement::{CarJourney, Links, Signals};
use lc_network::ChQuery;
use lc_network::{ContractionHierarchy, EdgeSpec, Graph, Modes, NodeId, Profile};
use lc_transit::Timetable;

/// Simulated time, in milliseconds since the start of day 0.
pub type SimTime = u64;

pub const MS_PER_SECOND: SimTime = 1_000;
pub const MS_PER_DAY: SimTime = 24 * 60 * 60 * MS_PER_SECOND;

/// A household reconsiders its cars on average once every this many days.
pub const RECONSIDER_CARS_EVERY: u64 = 50;

/// Fixed movement tick. All simulation steps advance by exactly this much.
pub const TICK_MS: SimTime = MS_PER_SECOND;

/// Side of the cells households are averaged over for [`City::area_wealth`], metres.
pub const WEALTH_CELL_M: f32 = 140.0;

/// The full state of one city. Everything the simulation knows lives here,
/// so a save file is a serialization of this struct.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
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
    /// The player's policy levers. Applied to the models each day.
    pub policies: Policies,
    /// Unit costs of running the city.
    pub costs: Costs,
    /// Export-sector jobs (the city's economic base): firms that sell
    /// outside the city. Shops and services then grow with population.
    pub base_jobs: u32,
    /// Most export jobs the town has had: a town that loses its draw
    /// keeps at least half of them (see [`City::grow_economy`]).
    #[serde(default)]
    pub peak_base_jobs: u32,
    /// Export jobs the region sent the town when it was founded: what any
    /// town gets. What the town offers firms lifts the most it can hold
    /// above this (see [`City::base_ceiling`]). 0 until the first day's
    /// growth, which takes the base as it stands then (as in older saves).
    #[serde(default)]
    pub founding_base_jobs: u32,
    /// Money the city has in hand; below 0, its debt (see
    /// [`City::keep_books`]). A new town starts with [`STARTING_FUNDS`].
    #[serde(default = "starting_funds")]
    pub treasury: f64,
    /// How far the city has cut back to pay its debts, 0 to 1: streets
    /// go unmended and services lose staff (see [`MAX_WEAR`] and
    /// [`MAX_SERVICE_CUT`]). Rises while in debt, falls once out of it.
    #[serde(default)]
    pub austerity: f32,
    /// How well the town connects people to jobs, as newcomers and firms
    /// see it: 1 where its homes reach a typical share of its jobs (see
    /// [`City::measure_appeal`]), clamped to 0.2..2. Measured each
    /// morning of [`City::grow_day`]; it scales how many households move
    /// in and how fast export firms expand.
    #[serde(default = "neutral_appeal")]
    pub appeal: f32,
    /// Share of newly arrived workers with a car in the household who
    /// take a job in another town and drive out each morning. Each frees
    /// a job in town, which someone from another town drives in to take,
    /// so the town trades commuters with its region as real towns do.
    pub regional_share: f64,
    /// People from other towns who work here: the road into town they
    /// arrive by, and their workplace.
    pub incommuters: Vec<(NodeId, NodeId)>,
    pub opportunities: Opportunities,
    pub choice: ChoiceParams,
    /// Trips planned for the current day. Not saved: worked out again by
    /// [`City::replay_today`] (or the next day) after loading.
    #[serde(skip)]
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
    /// When true, traffic days keep every car's link exit times in
    /// [`City::last_drive`] so a viewer can replay the day.
    pub record_drives: bool,
    /// Not saved, like [`City::trips`].
    #[serde(skip)]
    pub last_drive: Option<RecordedDrive>,
    /// With [`City::record_drives`], everyone who walked or cycled on the
    /// last traffic day, with their routes. Not saved, like [`City::trips`].
    #[serde(skip)]
    pub last_foot: Option<foot::RecordedFoot>,
    /// People walking along each edge in a day (see [`foot::walk_volume`]),
    /// averaged over recent days: shops pay for passing trade. Empty until
    /// people have walked on today's streets; cleared when the network is
    /// rebuilt, since edges then no longer line up.
    #[serde(default)]
    pub foot_volume: Vec<f32>,
    /// Walking and cycling routers do not depend on congestion, so they are
    /// reused across days until the network or timetable changes.
    #[serde(skip)]
    static_routers: Option<StaticRouters>,
    /// The editable street map, for cities drawn by the player. When set,
    /// `network` is always built from it.
    pub street_map: Option<StreetMap>,
    /// Transit lines drawn by the player; the timetable is built from them.
    pub lines: Vec<LineSpec>,
    /// Transit stations the player placed. Every line starts at one.
    pub stations: Vec<Station>,
    /// Earlier (map, lines, stations) states, for undo.
    #[serde(skip)]
    pub(crate) history: Vec<(StreetMap, Vec<LineSpec>, Vec<Station>)>,
    /// The land under the city: hills, lakes and rivers. `None` is flat,
    /// dry land everywhere. Generated land is saved as how it was
    /// generated and made again on load (see [`save`]).
    #[serde(with = "save::compact_terrain")]
    pub terrain: Option<Terrain>,
    /// Height of every node, metres: the ground, or a bridge deck over
    /// water. Empty on flat land. Walking and cycling times include the
    /// slope between nodes.
    pub node_heights: Vec<f32>,
    /// Junctions where the player switched traffic signals on or off,
    /// overriding the default (signals where an avenue meets other
    /// streets, see [`lc_movement::signals::default_signalised`]).
    pub signal_overrides: std::collections::BTreeMap<u32, bool>,
    /// The streets and stations the lots were last laid out round (see
    /// [`City::lay_out_lots`]): an edit lays out afresh only the land near
    /// what changed since. `None` lays out the whole city.
    #[serde(default)]
    pub laid_out: Option<LaidOut>,
    /// The ground graded to the streets (see [`City::graded_ground`]),
    /// with a fingerprint of the terrain it was made from.
    #[serde(skip)]
    graded: Option<(u64, GradedGround)>,
    /// Households that moved in during today, hour by hour (see
    /// [`City::grow_day`]), so a viewer can show them arriving as its clock
    /// passes. Empty before the first day of growth.
    #[serde(default)]
    pub arrivals_today: Vec<Arrival>,
    /// Lots whose house or block of flats has stood with nobody living
    /// in it, by lot, with the day it was first found empty (see
    /// [`City::take_down_empty`]).
    #[serde(default)]
    pub empty_since: std::collections::BTreeMap<u32, u32>,
}

/// Households moving in together at one time of day.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Arrival {
    /// Time of day, ms after midnight.
    pub at_ms: u32,
    pub households: u32,
    pub people: u32,
    /// Index of the first of these households in the population when
    /// they came (households that leave later shift it down).
    #[serde(default)]
    pub first_household: u32,
}

/// Steepest approach ramp to a bridge, rise over run.
pub const MAX_RAMP_GRADE: f32 = 0.06;

/// Lots steeper than this (rise over run) are left as open hillside.
pub const MAX_BUILD_GRADE: f32 = 0.3;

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

/// Default [`City::regional_share`]. With about six households in ten
/// owning a car, roughly three workers in ten work in another town, as in
/// many small towns.
pub const REGIONAL_SHARE: f64 = 0.5;

/// Fastest the export base grows in a day, as a share of itself, while
/// it is well below the most the town can hold (see
/// [`City::grow_economy`]).
pub const BASE_GROWTH_PER_DAY: f32 = 0.02;
/// Share of the gap between the export base and the most the town can
/// hold (see [`City::base_ceiling`]) that closes each day: firms come
/// quickly to a town with room for them and slowly as it fills.
pub const BASE_CLOSE_PER_DAY: f32 = 0.04;
/// Export jobs a town that offers firms nothing beyond any town in the
/// region can hold, as a share of those it was founded with: a bare grid
/// of streets loses about one in ten of them, so it declines slowly
/// from its first peak, and one school (which serves only a part of the
/// town) is enough to hold the families already there.
pub const BARE_CEILING: f32 = 0.9;
/// Draw of schools, libraries and clinics within a walk of every home:
/// with parks too, a full set of town services holds a quarter more
/// export jobs than the town was founded with, and its own staff and
/// the families it draws add more people still.
pub const SERVICE_DRAW: f32 = 0.5;
/// How well schools, libraries and clinics within a walk serve the
/// households at `node`: their share of the floor space (see
/// [`City::service_m2_per_household`]) over
/// [`SERVED_M2_PER_HOUSEHOLD`], at most 1. A school crowded by more
/// households than it was built for serves each of them only in part.
pub fn served(loc: &Location, node: usize) -> f32 {
    loc.service_m2_per_household
        .get(node)
        .map_or(0.0, |&m2| (m2 / SERVED_M2_PER_HOUSEHOLD).min(1.0))
}

/// The school that teaches pupils up to `rung`.
fn school_teaching(rung: lc_agents::Education) -> Public {
    match rung {
        lc_agents::Education::None | lc_agents::Education::Primary => Public::School,
        lc_agents::Education::HighSchool => Public::HighSchool,
        lc_agents::Education::College => Public::College,
    }
}

/// The city's buildings that serve the households around them (see
/// [`served`]): every rung of the school ladder, libraries and clinics.
pub const CIVIC_SERVICES: [Public; 5] = [
    Public::School,
    Public::HighSchool,
    Public::College,
    Public::Library,
    Public::Clinic,
];

/// Money a new town starts with: the region's grant to found it, enough
/// to run a metro line or a wide grid of streets for a month or two
/// before its taxes come in.
pub const STARTING_FUNDS: f64 = 1_000_000.0;

fn starting_funds() -> f64 {
    STARTING_FUNDS
}

/// How much slower worn streets are to drive at full austerity (see
/// [`City::austerity`]): potholes and patched surfaces.
pub const MAX_WEAR: f32 = 0.25;
/// Share of street upkeep left undone at full austerity.
pub const MAX_ROAD_SAVING: f32 = 0.5;
/// Share of the staff and opening hours of schools, libraries and
/// clinics cut at full austerity, and of their running costs saved.
pub const MAX_SERVICE_CUT: f32 = 0.3;
/// Days of debt that bring full austerity; it takes half as long to
/// undo once the books balance.
pub const AUSTERITY_DAYS: f32 = 60.0;

/// Draw of a workforce schooled past the region's: firms that need
/// graduates (offices, labs) come where they can hire them. Each point of
/// working-age residents with a college degree above
/// [`REGION_COLLEGE_SHARE`] adds this much draw a hundredth: a town whose
/// young all go through college pulls in a few hundred more office jobs
/// over the years, not overnight.
pub const SKILL_DRAW: f32 = 4.0;
/// Share of working-age adults (22 to 65) with a college degree in the
/// region newcomers come from (see `lc_agents::population::regional_education`).
pub const REGION_COLLEGE_SHARE: f32 = 0.32;

/// Floor area a lot is valued for, per m² of lot, when the land tax
/// values it (see [`City::budget`]).
pub const LOT_FLOOR_RATIO: f32 = 0.7;

/// Share of households who want a house rather than a flat in a town too
/// new to tell (see [`City::house_demand_share`]).
pub const HOUSE_SHARE: f32 = 0.5;
/// Below this age a person counts as a child of their household (see
/// [`City::house_demand_share`]).
pub const CHILD_AGE: u8 = 18;

/// Draw of a park within a walk of every home.
pub const PARK_DRAW: f32 = 0.15;
/// Share of the export jobs a town can hold that it loses for each unit
/// of delay on its roads (see [`DayStats::jam_delay`]): where
/// yesterday's drives took 40% longer than on quiet streets, it holds
/// 30% fewer. Firms settle where staff and goods get through.
pub const JAM_DRAW: f32 = 0.75;
/// Draw of a frequent transit stop within a walk of every home: frequent
/// transit puts the region's jobs and workers within reach without a
/// car, the biggest single lift a town can get.
pub const TRANSIT_DRAW: f32 = 2.1;
/// Civic floor space a household needs to count as fully served (see
/// [`served`]), as the shares come out after the walk decay: about a
/// quarter of the 2.5 m² of school places, clinic and library a
/// household uses, since even neighbours a few minutes away count at
/// half weight on each side. A two-storey school on an ordinary lot
/// serves some 500 households, a quarter of a small town.
pub const SERVED_M2_PER_HOUSEHOLD: f32 = 0.6;
/// How much more a newcomer favours a home well served by schools,
/// libraries and clinics (see [`served`]) over one without:
/// families choose their street by its school.
pub const SERVICE_PULL: f32 = 1.0;
/// Spread in the order households leave a declining town (see
/// [`City::move_out`]), on the 0 to 1 scale of [`served`]: a family a
/// fifth better served may still leave before one with no school near.
pub const LEAVE_JITTER: f32 = 0.2;
/// Park a home must reach on foot, after the decay with walking time (see
/// [`access::parks_on_foot`]), to have one nearby: a park of one lot
/// about five minutes' walk away.
pub const NEARBY_PARK_M2: f32 = 150.0;
/// Farthest a home stands from a transit stop, straight line, and still
/// counts as served by it: about a five-minute walk.
pub const TRANSIT_WALK_M: f32 = 400.0;
/// Longest wait between vehicles at which a line counts as frequent.
pub const FREQUENT_HEADWAY_MIN: u32 = 15;
/// Export jobs a new town on a blank map starts with: what the region
/// sends any small town. A bare grid of streets grows to 3,000 to 5,000
/// people on them, and anything more the player must draw.
pub const SMALL_TOWN_BASE_JOBS: u32 = 700;
/// Fastest the export base shrinks in a day, as a share of itself, in a
/// town holding more than it can (see [`City::grow_economy`]): firms
/// drift away slowly.
pub const BASE_DECLINE_PER_DAY: f32 = 0.004;
/// Days a building of homes stands with nobody living in it before its
/// owner gives up and it comes down, leaving the lot free.
pub const ABANDON_DAYS: u32 = 30;
/// Most households that move away in a day, as a share of all.
pub const LEAVE_SHARE_PER_DAY: f32 = 0.01;
/// Share of the jobs firms want that may stand open before they stop
/// expanding.
pub const MAX_JOB_VACANCY: f32 = 0.05;
/// Workers a household brings before the town has enough residents to
/// measure it: about what newcomers bring.
pub const WORKERS_PER_HOUSEHOLD: f32 = 0.9;
/// [`City::appeal`] of a town not yet measured (and of older saves).
fn neutral_appeal() -> f32 {
    1.0
}

/// Share of a town's jobs that its homes typically reach, weighted by
/// travel time (see [`City::measure_appeal`]): an appeal of 1. Demo towns
/// on every landform measure 0.56 to 0.66 in their first 60 days.
pub const TYPICAL_JOB_REACH: f32 = 0.6;
/// Bounds of [`City::appeal`].
pub const MIN_APPEAL: f32 = 0.2;
pub const MAX_APPEAL: f32 = 2.0;

/// Directions around town in which [`City::gateways`] finds a road out.
const GATEWAY_SECTORS: usize = 8;

/// Hours of the day in which developers decide what to build: four
/// rounds, evenly spread (crews work shifts round the clock), each what a whole day's round was when days were four times
/// shorter to play. A day stands in for months of development, and a
/// played day lasts minutes: at this pace a town grows about as fast per
/// minute of play as it did then.
pub const DEVELOP_HOURS: [u64; 4] = [0, 6, 12, 18];

/// Households a town with no one in it yet can take in per day at the
/// pace growth was tuned at (see [`City::arrivals_per_day`]). Word of a
/// new town spreads slowly: a bare grid fills over three weeks or so,
/// reaching nine tenths of its first peak around day 20, rather than in
/// ten days. Once a town has people, its own growth (2% of its households
/// a day) soon outweighs this, so lifting a limit later still brings
/// newcomers as fast as before.
pub const FIRST_ARRIVALS: f32 = 10.0;

/// Fewest newcomers developers build work space ahead for (see
/// [`City::floor_demand`]): about a street's worth, what a new town took
/// in over its first day or so before [`FIRST_ARRIVALS`] slowed its
/// start. Less leaves too little demand for even one block of offices or
/// workshops, and a town with no room for jobs takes in no one.
pub const FIRST_BUILD_AHEAD: f32 = 200.0;

/// How much a city grows in a day, relative to the pace it was first
/// tuned at: one tuned day per development round.
pub const GROWTH_PACE: f32 = DEVELOP_HOURS.len() as f32;

/// How much a m² of park draws people out in their free time, against
/// 0.01 per m² of cafés and bars and 0.3 per home (visiting friends): a
/// half-hectare park draws about as many as 330 homes.
pub const PARK_VISITS_PER_M2: f32 = 0.02;

/// Days of arrivals developers build ahead for: space that newcomers at
/// today's pace could fill in this time. More would stand empty.
pub const LEASE_UP_DAYS: f32 = 5.0 / GROWTH_PACE;

/// Growth runs hour by hour through the day.
pub const MS_PER_HOUR: SimTime = 60 * 60 * MS_PER_SECOND;
pub const GROWTH_STEPS_PER_DAY: u64 = 24;

/// How long a building takes to put up, ms: a couple of hours for the
/// site and most of an hour for each storey. (Real building takes months;
/// a day stands in for that time.)
pub fn build_ms(floors: u8) -> u32 {
    ((2.0 + 0.8 * floors as f64) * MS_PER_HOUR as f64) as u32
}

/// Yearly household income from which a household pays for space: it
/// looks for a large home (see [`lc_land::LARGE_HOME_M2`]), and lives in
/// an ordinary one only while none is free. About one household in six.
pub const RICH_INCOME: f32 = 90_000.0;
/// Share of newcomers who are rich, until enough have moved in to tell.
pub const RICH_SHARE: f32 = 0.17;

/// Change in the housing rent level in each development round while
/// homes are short or standing empty (see [`City::update_rent_level`]):
/// 1% a round, so 30 rounds of shortage raise rents by a third.
pub const RENT_DRIFT: f32 = 0.01;
/// Share of homes empty below which the market counts as tight: only
/// homes between tenants.
pub const TIGHT_VACANCY: f32 = 0.03;
/// Share of homes empty above which landlords cut rents back.
pub const SLACK_VACANCY: f32 = 0.10;
/// Highest the housing rent level climbs.
pub const MAX_RENT_LEVEL: f32 = 3.0;

/// Every car journey of the last traffic day with its link exit times.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RecordedDrive {
    pub journeys: Vec<CarJourney>,
    pub trace: lc_movement::Trace,
    pub links: Links,
}

impl RecordedDrive {
    /// Every car on the road at time `t` (ms since midnight of that day):
    /// the link it is on and how far along it, 0..1.
    pub fn cars_at(&self, t: lc_movement::Time) -> Vec<(u32, u32, f32)> {
        self.cars_slowed(t, 1.0)
    }

    /// Cars as a viewer shows them in slow motion: each leaves at its
    /// departure time but drives `slow` times slower, so at `t` it is where
    /// it really was at `depart + (t - depart) / slow`. Routes and order
    /// are the simulated ones; only the pace is stretched.
    pub fn cars_slowed(&self, t: lc_movement::Time, slow: f64) -> Vec<(u32, u32, f32)> {
        self.cars_detailed(t, slow)
            .into_iter()
            .map(|c| (c.journey, c.link, c.progress.min(1.0)))
            .collect()
    }

    /// Cars as [`RecordedDrive::cars_slowed`] shows them, with each car's
    /// own moment of the real day and whether it is on its last link.
    pub fn cars_detailed(&self, t: lc_movement::Time, slow: f64) -> Vec<CarAt> {
        let slow = slow.max(1.0);
        self.journeys
            .iter()
            .enumerate()
            .filter_map(|(j, journey)| {
                let at = journey.depart
                    + (t.checked_sub(journey.depart)? as f64 / slow) as lc_movement::Time;
                let p = lc_movement::car_progress(&self.links, journey, self.trace.exits(j), at)?;
                Some(CarAt {
                    journey: j as u32,
                    link: p.link,
                    progress: p.progress,
                    at,
                    last: p.step + 1 == journey.links.len(),
                })
            })
            .collect()
    }
}

/// A car on the road at a moment of a replay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarAt {
    pub journey: u32,
    pub link: u32,
    /// See [`lc_movement::Progress::progress`]: above 1 while waiting.
    pub progress: f32,
    /// The moment of the real day this car is shown at (with slow motion
    /// each car runs on its own clock).
    pub at: lc_movement::Time,
    /// On the last link of its trip (it parks there, so never waits at
    /// that link's signal).
    pub last: bool,
}

/// Summary of one simulated day of traffic.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct DayStats {
    pub day: u64,
    pub car_trips: usize,
    /// Mean actual driving time per car trip, minutes.
    pub mean_car_minutes: f64,
    /// Mean free-flow driving time for the same routes, minutes.
    pub mean_free_flow_minutes: f64,
    /// Mean driving time for the same routes on empty streets, minutes:
    /// free flow plus the mean wait at each red light (see
    /// [`lc_movement::Links::quiet_ms`]). 0 in days saved before it was kept.
    #[serde(default)]
    pub mean_quiet_minutes: f64,
    /// Per-edge mean experienced driving time.
    pub link_mean_ms: Vec<u32>,
    /// Per-edge peak hourly volume.
    pub link_peak_hour_volume: Vec<u32>,
    /// Per-edge daily volume.
    pub link_volume: Vec<u32>,
}

impl DayStats {
    /// How much longer drives took than on empty streets, red lights
    /// included, as a share of that time: 0 with no queues. Waiting out
    /// a red light is not a jam; queueing behind other cars is.
    pub fn jam_delay(&self) -> f64 {
        let quiet = if self.mean_quiet_minutes > 0.0 {
            self.mean_quiet_minutes
        } else {
            self.mean_free_flow_minutes
        };
        if quiet > 0.0 {
            (self.mean_car_minutes / quiet - 1.0).max(0.0)
        } else {
            0.0
        }
    }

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
            policies: Policies::default(),
            costs: Costs::default(),
            base_jobs: 0,
            peak_base_jobs: 0,
            founding_base_jobs: 0,
            treasury: STARTING_FUNDS,
            austerity: 0.0,
            appeal: 1.0,
            regional_share: REGIONAL_SHARE,
            incommuters: Vec::new(),
            opportunities: Opportunities::default(),
            choice: ChoiceParams::default(),
            trips: Vec::new(),
            car_weights: Vec::new(),
            days_learned: 0,
            last_day: None,
            record_drives: false,
            last_drive: None,
            last_foot: None,
            foot_volume: Vec::new(),
            static_routers: None,
            street_map: None,
            lines: Vec::new(),
            stations: Vec::new(),
            history: Vec::new(),
            terrain: None,
            node_heights: Vec::new(),
            signal_overrides: Default::default(),
            laid_out: None,
            graded: None,
            arrivals_today: Vec::new(),
            empty_since: Default::default(),
        }
    }

    /// Traffic signals on today's streets: the defaults with the player's
    /// switches applied.
    pub fn signals(&self) -> Signals {
        let overrides: Vec<(u32, bool)> = self
            .signal_overrides
            .iter()
            .map(|(&n, &on)| (n, on))
            .collect();
        Signals::with_overrides(&self.network, &overrides)
    }

    /// Switches the signals at junction `node` on or off. Returns whether
    /// the junction has signals afterwards (a junction of fewer than three
    /// streets, or with all its streets along one line, cannot).
    pub fn set_signal(&mut self, node: u32, on: bool) -> bool {
        if node as usize >= self.network.node_count() {
            return false;
        }
        self.signal_overrides.insert(node, on);
        self.signals().at(node).is_some()
    }

    /// Copies policy levers into the model inputs that read them.
    pub fn apply_policies(&mut self) {
        let p = &self.policies;
        self.choice.transit_fare = p.transit_fare;
        self.choice.parking_price = p.parking_price;
        self.choice.car_cost_per_hour =
            lc_agents::ChoiceParams::default().car_cost_per_hour + p.fuel_tax_per_hour;
        self.build_rules = BuildRules {
            max_floors: p.max_floors,
            max_far: p.max_far,
            max_lot_coverage: p.max_lot_coverage,
            parking_per_home: p.parking_per_home,
            parking_per_100m2_commercial: p.parking_per_100m2_commercial,
        };
        self.market.building_tax_rate = p.building_tax_rate;
    }

    /// The streets as cars drive them: signals at junctions, and worn
    /// surfaces slower in a city cutting back (see [`MAX_WEAR`]).
    pub fn links(&self) -> Links {
        let mut links = Links::from_graph(&self.network).with_signals(self.signals());
        let wear = 1.0 + MAX_WEAR * self.austerity;
        if wear > 1.0 {
            for t in &mut links.free_ms {
                *t = (*t as f32 * wear).round() as u32;
            }
        }
        links
    }

    /// Books today's balance (see [`City::budget`]) and adjusts the
    /// city's cutbacks: in debt they deepen by 1/[`AUSTERITY_DAYS`] a
    /// day, out of it they ease twice as fast. Mild and recoverable: the
    /// cuts save money, so a town that is not hopelessly overbuilt works
    /// its way back.
    pub fn keep_books(&mut self) {
        self.treasury += self.budget().balance();
        let step = 1.0 / AUSTERITY_DAYS;
        self.austerity = if self.treasury < 0.0 {
            (self.austerity + step).min(1.0)
        } else {
            (self.austerity - 2.0 * step).max(0.0)
        };
    }

    /// Today's budget from the current buildings, land, trips and service.
    pub fn budget(&self) -> DailyBudget {
        let n = self.network.node_count();
        let building_value: f64 = self
            .land
            .buildings
            .iter()
            .map(|b| b.total_floor_m2() as f64 * self.market.build_cost_m2 as f64)
            .sum();
        // Land value: what housing on it would earn, capitalised, times a
        // residual share (land is typically 30% of property value). An
        // empty lot is worth that only as far as someone would build on
        // it: the floor space wanted beyond what stands is shared among
        // the empty lots, so a grid laid far past the town's demand does
        // not tax its empty edges at the rent of a full town.
        let land_value: f64 = if self.policies.land_tax_rate > 0.0 {
            let loc = self.location();
            let stock = lc_land::develop::Stock::of(&self.land);
            let wanted: f32 = self.market.demand_m2.iter().sum();
            let standing: f32 = stock.m2.iter().sum();
            let empty_m2: f32 = self
                .land
                .parcels
                .iter()
                .enumerate()
                .filter(|(i, _)| self.land.occupant[*i].is_none())
                .map(|(_, p)| p.area_m2 * LOT_FLOOR_RATIO)
                .sum();
            let empty_share = ((wanted - standing).max(0.0) / empty_m2.max(1.0)).min(1.0) as f64;
            self.land
                .parcels
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let rent = lc_land::develop::location_rent(&loc, p.node as usize)
                        [Use::Housing.index()] as f64;
                    let full = p.area_m2 as f64 * rent * LOT_FLOOR_RATIO as f64
                        / self.market.cap_rate as f64
                        * 0.3;
                    if self.land.occupant[i].is_some() {
                        full
                    } else {
                        full * empty_share
                    }
                })
                .sum()
        } else {
            0.0
        };
        // Roads the city must maintain: every street it has laid, built
        // on or not, and every bridge.
        let mut lane_km = 0.0;
        let mut bridge_lane_km = 0.0;
        for u in 0..n as u32 {
            for e in self.network.out_edges(u) {
                if !e.modes.contains(lc_network::Modes::CAR) {
                    continue;
                }
                let bridge = self.is_bridge(u, e.to);
                let kmh = e.length_m as f64 / (e.car_ms.max(1) as f64 / 1000.0) * 3.6;
                let lanes = if kmh < 40.0 {
                    1.0
                } else if kmh <= 70.0 {
                    2.0
                } else {
                    3.0
                };
                let km = e.length_m as f64 / 1000.0 * lanes;
                if bridge {
                    bridge_lane_km += km;
                } else {
                    lane_km += km;
                }
            }
        }
        let transit_vehicle_hours: f64 = self
            .timetable
            .routes
            .iter()
            .flat_map(|r| r.trips.iter())
            .map(|t| (t.last().unwrap().0 - t.first().unwrap().1) as f64 / 3_600_000.0)
            .sum();
        let count = |m| self.trips.iter().filter(|t| t.mode == m).count() as u64;
        let car_hours: f64 = self
            .trips
            .iter()
            .filter(|t| t.mode == lc_agents::TravelMode::Car)
            .map(|t| t.expected_ms as f64 / 3_600_000.0)
            .sum();
        let inputs = BudgetInputs {
            building_value,
            land_value,
            transit_trips: count(lc_agents::TravelMode::Transit),
            car_trips: count(lc_agents::TravelMode::Car),
            car_hours,
            road_lane_km: lane_km,
            bridge_lane_km,
            transit_vehicle_hours,
            residents: self.population.person_count() as u64,
            household_income: self.population.hh_income.iter().map(|&i| i as f64).sum(),
            park_m2: self.land.park_m2() as f64,
            civic_m2: self
                .land
                .buildings
                .iter()
                .filter(|b| b.public.is_some())
                .map(|b| b.floor_m2[Use::Civic.index()] as f64)
                .sum(),
        };
        let mut b = lc_economy::daily_budget(&self.policies, &self.costs, &inputs);
        // Cutbacks save what they leave undone.
        let a = self.austerity as f64;
        b.roads *= 1.0 - MAX_ROAD_SAVING as f64 * a;
        b.services *= 1.0 - MAX_SERVICE_CUT as f64 * a;
        b.civic *= 1.0 - MAX_SERVICE_CUT as f64 * a;
        b
    }

    /// Jobs, people and shop floor space per node: what accessibility
    /// counts.
    pub fn opportunity_counts(&self) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        let n = self.network.node_count();
        let pop = &self.population;
        let mut people = vec![0f32; n];
        for &h in &pop.p_household {
            people[pop.hh_home[h as usize] as usize] += 1.0;
        }
        let mut jobs = vec![0f32; n];
        for w in self.local_jobs_held() {
            jobs[w as usize] += 1.0;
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
        // Jobs the economy will bring that have no building yet could go
        // on any lot, so they count spread evenly over the lots: where
        // more of the town is in reach, more of them are. This is what
        // makes the middle of a new town worth more than its edge before
        // anything is built.
        let placed: f32 = jobs.iter().sum();
        let unplaced = (self.job_demand().iter().sum::<f32>() - placed).max(0.0);
        if unplaced > 0.0 && !self.land.parcels.is_empty() {
            let each = unplaced / self.land.parcels.len() as f32;
            for p in &self.land.parcels {
                jobs[p.node as usize] += each;
            }
        }
        let retail = self.land.floor_by_node(Use::Retail, n);
        (jobs, people, retail)
    }

    /// Raw accessibility per node: jobs without a car, jobs by car,
    /// people on foot, shop floor space on foot. See [`access`].
    pub fn access_raw(&self) -> [Vec<f32>; 4] {
        let (jobs, people, retail) = self.opportunity_counts();
        let costs = self.trip_costs();
        let transit = access::transit_graph(&self.network, &self.timetable, &costs);
        let (transit_jobs, (car_jobs, (walk_people, walk_retail))) = rayon::join(
            || access::without_car(&transit, &jobs),
            || {
                rayon::join(
                    || access::by_car(&self.network, &self.car_weights, &costs, &jobs),
                    || {
                        rayon::join(
                            || access::on_foot(&self.network, &costs, &people),
                            || access::on_foot(&self.network, &costs, &retail),
                        )
                    },
                )
            },
        );
        [transit_jobs, car_jobs, walk_people, walk_retail]
    }

    /// How the median household weighs time and money on a trip, from
    /// today's fares, prices and the mode-choice weights.
    pub fn trip_costs(&self) -> access::TripCosts {
        let mut incomes = self.population.hh_income.clone();
        incomes.sort_by(|a, b| a.total_cmp(b));
        let income = incomes
            .get(incomes.len() / 2)
            .map_or(access::DEFAULT_INCOME, |&i| i as f64);
        // As in mode choice: value of time is a share of the hourly wage.
        let vot = self.choice.value_of_time_share * income / 2000.0 / 60.0;
        access::TripCosts::new(&self.choice, vot)
    }

    /// How well off the neighbourhood of each parcel is, 0..1: where the
    /// mean income of the households living within about 200 m of it (in
    /// the 3 x 3 cells of [`WEALTH_CELL_M`] around its front) ranks among
    /// all parcels', 0 the poorest. 0.5 where nobody lives near.
    /// Looks only: the viewer draws richer and poorer variants of a
    /// building from it.
    pub fn area_wealth(&self) -> Vec<f32> {
        let pop = &self.population;
        let pos = self.network.positions();
        let cell = |[x, y]: [f32; 2]| {
            (
                (x / WEALTH_CELL_M).floor() as i32,
                (y / WEALTH_CELL_M).floor() as i32,
            )
        };
        // Income and households per cell, in a sorted map so sums never
        // depend on hash order.
        let mut cells: std::collections::BTreeMap<(i32, i32), (f64, u32)> = Default::default();
        for (h, &home) in pop.hh_home.iter().enumerate() {
            let Some(&p) = pos.get(home as usize) else {
                continue;
            };
            let c = cells.entry(cell(p)).or_default();
            c.0 += pop.hh_income[h] as f64;
            c.1 += 1;
        }
        let means: Vec<Option<f32>> = self
            .land
            .parcels
            .iter()
            .map(|p| {
                let [[x0, y0], [x1, y1]] = p.front;
                let at = if p.front == [[0.0; 2]; 2] {
                    pos.get(p.node as usize).copied().unwrap_or_default()
                } else {
                    [(x0 + x1) / 2.0, (y0 + y1) / 2.0]
                };
                let (cx, cy) = cell(at);
                let (mut sum, mut n) = (0.0, 0);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        if let Some(&(s, k)) = cells.get(&(cx + dx, cy + dy)) {
                            sum += s;
                            n += k;
                        }
                    }
                }
                (n > 0).then(|| (sum / n as f64) as f32)
            })
            .collect();
        // Ranked against each other, so a town of any income has its
        // poorer and richer quarters.
        let mut sorted: Vec<f32> = means.iter().flatten().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let last = sorted.len().saturating_sub(1).max(1) as f32;
        means
            .iter()
            .map(|m| m.map_or(0.5, |m| sorted.partition_point(|&i| i < m) as f32 / last))
            .collect()
    }

    /// Cars per household, citywide.
    pub fn cars_per_household(&self) -> f32 {
        let cars = &self.population.hh_cars;
        if cars.is_empty() {
            return access::DEFAULT_CARS_PER_HOUSEHOLD;
        }
        cars.iter().map(|&c| c as f32).sum::<f32>() / cars.len() as f32
    }

    /// Share of adults who have a household car to drive: a household
    /// with one car and two adults leaves one of them travelling without.
    pub fn car_share(&self) -> f32 {
        let pop = &self.population;
        let mut adults = vec![0u32; pop.household_count()];
        for (p, &h) in pop.p_household.iter().enumerate() {
            if pop.p_age[p] >= 18 {
                adults[h as usize] += 1;
            }
        }
        let total: u32 = adults.iter().sum();
        if total == 0 {
            return access::DEFAULT_CAR_SHARE;
        }
        let drivers: u32 = adults
            .iter()
            .zip(&pop.hh_cars)
            .map(|(&a, &c)| a.min(c as u32))
            .sum();
        drivers as f32 / total as f32
    }

    /// Location quality of every node on absolute scales: the same score
    /// means the same reach in any city, so a faster network raises every
    /// place rather than only reshuffling them.
    pub fn location(&self) -> Location {
        let [transit_jobs, car_jobs, walk_people, walk_retail] = self.access_raw();
        let scale = |v: Vec<f32>, reference: f32| -> Vec<f32> {
            v.into_iter().map(|a| access::score(a, reference)).collect()
        };
        Location {
            transit_jobs: scale(transit_jobs, access::REF_JOBS),
            car_jobs: scale(car_jobs, access::REF_JOBS),
            walk_people: scale(walk_people, access::REF_PEOPLE),
            walk_retail: scale(walk_retail, access::REF_RETAIL_M2),
            car_share: self.car_share(),
            margin: [0.0; 5],
            cars_per_household: self.cars_per_household(),
            passers: self.passers(),
            walk_parks: self.walk_parks(),
            walk_services: self.walk_services(),
            service_m2_per_household: self.service_m2_per_household(),
            noise_db: self.noise_db(),
        }
        .with_margin(self.land.parcels.iter().map(|p| p.node as usize))
    }

    /// Parks within a short walk of every node, scored (see
    /// [`access::parks_on_foot`]); empty when the city has no parks.
    pub fn walk_parks(&self) -> Vec<f32> {
        let parks = self.land.park_m2_by_node(self.network.node_count());
        if parks.iter().all(|&a| a <= 0.0) {
            return Vec::new();
        }
        access::parks_on_foot(&self.network, &self.trip_costs(), &parks)
            .into_iter()
            .map(|a| access::score(a, access::REF_PARK_M2))
            .collect()
    }

    /// Road traffic noise at every node, dB (see [`noise`]): from the
    /// last traffic day's volumes, or what streets of each kind typically
    /// carry before there is one.
    pub fn noise_db(&self) -> Vec<f32> {
        let volume = self
            .last_day
            .as_ref()
            .map_or(&[][..], |d| &d.link_volume[..]);
        noise::node_noise_db(&self.network, volume)
    }

    /// Civic floor space of the city's schools, libraries and clinics
    /// within a short walk of every node, scored (see
    /// [`access::services_on_foot`]); empty when the city has none.
    pub fn walk_services(&self) -> Vec<f32> {
        let n = self.network.node_count();
        let mut floor = vec![0f32; n];
        for kind in CIVIC_SERVICES {
            for (f, a) in floor
                .iter_mut()
                .zip(self.land.public_floor_by_node(kind, n))
            {
                *f += a;
            }
        }
        if floor.iter().all(|&a| a <= 0.0) {
            return Vec::new();
        }
        // Staff cuts serve fewer people from the same floor space.
        let open = 1.0 - MAX_SERVICE_CUT * self.austerity;
        for f in &mut floor {
            *f *= open;
        }
        access::services_on_foot(&self.network, &self.trip_costs(), &floor)
            .into_iter()
            .map(|a| access::score(a, access::REF_SERVICE_M2))
            .collect()
    }

    /// Civic floor of schools, libraries and clinics each household at a
    /// node can count on, m², shared among all the households within a
    /// walk (see [`access::services_per_household`]); empty when the city
    /// has none.
    pub fn service_m2_per_household(&self) -> Vec<f32> {
        let n = self.network.node_count();
        let mut floor = vec![0f32; n];
        for kind in CIVIC_SERVICES {
            for (f, a) in floor
                .iter_mut()
                .zip(self.land.public_floor_by_node(kind, n))
            {
                *f += a;
            }
        }
        if floor.iter().all(|&a| a <= 0.0) {
            return Vec::new();
        }
        // Staff cuts serve fewer people from the same floor space.
        let open = 1.0 - MAX_SERVICE_CUT * self.austerity;
        for f in &mut floor {
            *f *= open;
        }
        let mut households = vec![0f32; n];
        for &h in &self.population.hh_home {
            households[h as usize] += 1.0;
        }
        access::services_per_household(&self.network, &self.trip_costs(), &floor, &households)
    }

    /// Lays out lot `parcel` as a park (`on`), taking down whatever stood
    /// on it, or gives a park back to developers as an empty lot. Returns
    /// whether anything changed: false for an unknown lot, or one that
    /// already is (or is not) a park.
    pub fn set_park(&mut self, parcel: usize, on: bool) -> bool {
        if !on && self.land.public_use(parcel) != Some(Public::Park) {
            return false;
        }
        self.set_public(parcel, on.then_some(Public::Park))
    }

    /// Lays out lot `parcel` as a park only if nothing stands on it: how
    /// a stroke of the park brush spreads, so painting never takes a
    /// home, a shop or a school down (replacing one is [`City::set_park`],
    /// asked for lot by lot). Returns whether anything changed.
    pub fn paint_park(&mut self, parcel: usize) -> bool {
        parcel < self.land.parcels.len()
            && self.land.occupant[parcel].is_none()
            && self.set_park(parcel, true)
    }

    /// The network node nearest a point, if the network has any.
    pub(crate) fn nearest_node(&self, p: [f32; 2]) -> Option<u32> {
        let pos = self.network.positions();
        (0..pos.len())
            .filter(|&n| !self.network.out_edges(n as u32).is_empty())
            .min_by(|&a, &b| {
                let d = |n: usize| (pos[n][0] - p[0]).hypot(pos[n][1] - p[1]);
                d(a).total_cmp(&d(b))
            })
            .map(|n| n as u32)
    }

    /// Puts the city's `kind` (a park, school, library or clinic) on lot
    /// `parcel`, taking down whatever stood there; with `None`, gives
    /// whatever the city kept there back to developers as an empty lot.
    /// Returns whether anything changed: false for an unknown lot, one
    /// that already holds `kind`, or (for `None`) a lot the city does not
    /// keep. Pupils go to the school now nearest them.
    pub fn set_public(&mut self, parcel: usize, kind: Option<Public>) -> bool {
        if parcel >= self.land.parcels.len() {
            return false;
        }
        let was = self.land.public_use(parcel);
        if was == kind || (kind.is_none() && was.is_none()) {
            return false;
        }
        // As when a new street runs through a building, its residents and
        // workers stay on at the street corner until they find space.
        self.land.clear(parcel);
        if let Some(kind) = kind {
            let area = self.land.parcels[parcel].area_m2;
            let day = self.day().saturating_sub(1) as u32;
            self.land
                .build(Building::public(kind, parcel as u32, area, day));
        }
        if was.is_some_and(Public::is_school) || kind.is_some_and(Public::is_school) {
            self.assign_schools();
        }
        true
    }

    /// Sends every pupil to the city's school nearest their home, as the
    /// crow flies, on the rung of the ladder for their age (see
    /// [`Public::school_for_age`]): a primary school, a high school or a
    /// college. Where the city has built none of that rung, they go to
    /// its nearest school of any kind. Does nothing while the city has
    /// built no schools.
    pub fn assign_schools(&mut self) {
        let pos = self.network.positions();
        let schools: Vec<(Public, NodeId, [f32; 2])> = self
            .land
            .buildings
            .iter()
            .filter_map(|b| {
                let kind = b.public.filter(|k| k.is_school())?;
                let node = self.land.parcels[b.parcel as usize].node;
                Some((kind, node, pos[node as usize]))
            })
            .collect();
        if schools.is_empty() {
            return;
        }
        let has = |k: Public| schools.iter().any(|s| s.0 == k);
        let pop = &mut self.population;
        for p in 0..pop.p_school.len() {
            if pop.p_school[p].is_none() {
                continue;
            }
            let rung = Public::school_for_age(pop.p_age[p]);
            let home = pos[pop.hh_home[pop.p_household[p] as usize] as usize];
            let d = |s: &[f32; 2]| (s[0] - home[0]).hypot(s[1] - home[1]);
            let nearest = schools
                .iter()
                .filter(|s| !has(rung) || s.0 == rung)
                .min_by(|a, b| d(&a.2).total_cmp(&d(&b.2)).then(a.1.cmp(&b.1)))
                .map(|s| s.1);
            pop.p_school[p] = nearest;
        }
    }

    /// Jobs the city's economy supports: the export base plus local
    /// services (shops 0.10 and offices 0.12 per resident), by use.
    pub fn job_demand(&self) -> [f32; 5] {
        self.jobs_with_base(self.base_jobs as f32)
    }

    /// Jobs per use with `base` export jobs in the city.
    fn jobs_with_base(&self, base: f32) -> [f32; 5] {
        let residents = self.population.person_count() as f32;
        let mut jobs = [0.0; 5];
        jobs[Use::Retail.index()] = 0.10 * residents;
        jobs[Use::Office.index()] = 0.6 * base + 0.12 * residents;
        jobs[Use::Workshop.index()] = 0.4 * base;
        // Teachers, librarians, doctors and nurses: as many as the city's
        // own buildings have room for.
        jobs[Use::Civic.index()] = self
            .land
            .buildings
            .iter()
            .filter(|b| b.public.is_some())
            .map(|b| b.units(Use::Civic))
            .sum();
        if self.base_jobs == 0 {
            // A city without an explicit economic base employs its workers
            // in the classic 20 / 50 / 30 split.
            let workers = self
                .population
                .p_work
                .iter()
                .filter(|w| w.is_some())
                .count() as f32;
            jobs[Use::Retail.index()] = jobs[Use::Retail.index()].max(0.2 * workers);
            jobs[Use::Office.index()] = jobs[Use::Office.index()].max(0.5 * workers);
            jobs[Use::Workshop.index()] = 0.3 * workers;
        }
        jobs
    }

    /// Households the city can take in per day (see [`City::grow_day`]):
    /// 2% of its households and [`FIRST_ARRIVALS`] more at the pace it was
    /// tuned at, times [`GROWTH_PACE`].
    pub fn arrivals_per_day(&self) -> f32 {
        GROWTH_PACE
            * (0.02 * self.population.household_count() as f32 + FIRST_ARRIVALS)
            * self.appeal
    }

    /// Workers per household among the town's residents (those who work
    /// in other towns too), or [`WORKERS_PER_HOUSEHOLD`] until enough have
    /// moved in to tell. Housing is planned for the jobs at this rate: an
    /// assumed 1.15 where households really brought 0.92 workers left a
    /// fifth of the jobs open with no homes built for their workers, and
    /// growth stopped.
    pub fn workers_per_household(&self) -> f32 {
        let households = self.population.household_count();
        if households < 100 {
            return WORKERS_PER_HOUSEHOLD;
        }
        let workers = self
            .population
            .p_work
            .iter()
            .filter(|w| w.is_some())
            .count();
        (workers as f32 / households as f32).max(0.3)
    }

    /// The town's appeal (see [`City::appeal`]): the share of the town's
    /// jobs its homes reach (after the decay with generalised travel time
    /// in [`access`]), averaged over its housing units and relative to
    /// [`TYPICAL_JOB_REACH`]. A share, not a count, so a town is not more
    /// appealing merely for being big: it is for connecting the people it
    /// has to the jobs it has, by short distances, fast streets and good
    /// transit. A town with no homes yet has an appeal of 1.
    pub fn measure_appeal(&self, loc: &Location) -> f32 {
        let n = self.network.node_count();
        let homes = self.land.units_by_node(Use::Housing, n);
        let units: f32 = homes.iter().sum();
        let jobs: f32 = self.opportunity_counts().0.iter().sum();
        if units <= 0.0 || jobs <= 0.0 {
            return neutral_appeal();
        }
        // Back from the log score to jobs reached.
        let reach =
            |score: f32| access::REF_JOBS * (score.exp() - 1.0) / (std::f32::consts::E - 1.0);
        let sum: f32 = homes
            .iter()
            .enumerate()
            .filter(|(_, &h)| h > 0.0)
            .map(|(node, &h)| h * reach(loc.household_jobs(node)))
            .sum();
        let share = sum / units / jobs;
        (share / TYPICAL_JOB_REACH).clamp(MIN_APPEAL, MAX_APPEAL)
    }

    /// What the town offers firms beyond what any town in the region
    /// does: 0 for a bare grid of streets, more for every home the player
    /// has given a reason to live there. Firms grow where they find
    /// workers who want to live there. It adds up, over the town's homes,
    /// how well schools, libraries and clinics within a walk serve them
    /// ([`SERVICE_DRAW`] if all fully, see [`served`]), the share with a
    /// park within a walk ([`PARK_DRAW`], see [`NEARBY_PARK_M2`]), and
    /// with a frequent transit stop within a walk ([`TRANSIT_DRAW`], see
    /// [`TRANSIT_WALK_M`]). Jams are counted apart, in
    /// [`City::base_ceiling`].
    pub fn measure_draw(&self, loc: &Location) -> f32 {
        let n = self.network.node_count();
        let homes = self.land.units_by_node(Use::Housing, n);
        let units: f32 = homes.iter().sum();
        if units <= 0.0 {
            return 0.0;
        }
        let share = |has: &dyn Fn(usize) -> bool| -> f32 {
            (0..n)
                .filter(|&i| homes[i] > 0.0 && has(i))
                .map(|i| homes[i])
                .sum::<f32>()
                / units
        };
        let served = (0..n).map(|i| homes[i] * served(loc, i)).sum::<f32>() / units;
        let park = |i: usize| {
            loc.walk_parks
                .get(i)
                .is_some_and(|&s| access::unscore(s, access::REF_PARK_M2) >= NEARBY_PARK_M2)
        };
        let pos = self.network.positions();
        let stops: Vec<[f32; 2]> = self
            .lines
            .iter()
            .filter(|l| l.headway_min <= FREQUENT_HEADWAY_MIN)
            .flat_map(|l| l.stops.iter().map(|&s| pos[s as usize]))
            .collect();
        let transit = |i: usize| {
            let [x, y] = pos[i];
            stops
                .iter()
                .any(|s| (s[0] - x).hypot(s[1] - y) <= TRANSIT_WALK_M)
        };
        SERVICE_DRAW * served
            + PARK_DRAW * share(&park)
            + TRANSIT_DRAW * share(&transit)
            + SKILL_DRAW * (self.college_share() - REGION_COLLEGE_SHARE).max(0.0)
    }

    /// Share of working-age residents (22 to 65) with a college degree.
    pub fn college_share(&self) -> f32 {
        let pop = &self.population;
        let (mut adults, mut graduates) = (0u32, 0u32);
        for (&age, &e) in pop.p_age.iter().zip(&pop.p_education) {
            if (22..=65).contains(&age) {
                adults += 1;
                graduates += u32::from(e == lc_agents::Education::College);
            }
        }
        graduates as f32 / adults.max(1) as f32
    }

    /// The most export jobs the town can hold with the given draw (see
    /// [`City::measure_draw`]): those it was founded with times
    /// [`BARE_CEILING`] plus the draw, less [`JAM_DRAW`] of that for each
    /// unit of yesterday's delay on its roads (at most three quarters).
    /// Lifting one limit lets the town grow until the next one binds.
    pub fn base_ceiling(&self, draw: f32) -> f32 {
        let jams = (1.0 - JAM_DRAW * self.jam_delay()).max(0.25);
        self.founding_base_jobs as f32 * (BARE_CEILING + draw) * jams
    }

    /// Yesterday's [`DayStats::jam_delay`] (0 before any day of traffic
    /// has run).
    pub fn jam_delay(&self) -> f32 {
        self.last_day.as_ref().map_or(0.0, |d| d.jam_delay() as f32)
    }

    /// Export firms come to a town until it holds as many as it can (see
    /// [`City::base_ceiling`]), and drift away from one holding more. Each
    /// day, in the day's first round, the base closes
    /// [`BASE_CLOSE_PER_DAY`] of the gap, growing by at most
    /// [`BASE_GROWTH_PER_DAY`] and shrinking by at most
    /// [`BASE_DECLINE_PER_DAY`] of itself. Firms grow or drift away only
    /// once nearly every job in town is filled, and never shrink below
    /// half the most the town has had.
    fn grow_economy(&mut self, openings: f32, draw: f32) {
        if self.base_jobs == 0 {
            return;
        }
        if self.founding_base_jobs == 0 {
            self.founding_base_jobs = self.base_jobs;
        }
        self.peak_base_jobs = self.peak_base_jobs.max(self.base_jobs);
        let wanted: f32 = self.job_demand().iter().sum();
        if openings > MAX_JOB_VACANCY * wanted {
            // A town still filling its jobs is still growing: firms wait
            // for workers before expanding, and none give up on it yet.
            return;
        }
        let base = self.base_jobs as f32;
        let gap = self.base_ceiling(draw) - base;
        // Whole jobs: a change too slight to make half a job a day makes
        // none.
        let change = (BASE_CLOSE_PER_DAY * gap)
            .clamp(-BASE_DECLINE_PER_DAY * base, BASE_GROWTH_PER_DAY * base)
            .round();
        let floor = self.peak_base_jobs / 2;
        self.base_jobs = ((base + change).max(0.0) as u32).max(floor.min(self.base_jobs));
        self.peak_base_jobs = self.peak_base_jobs.max(self.base_jobs);
    }

    /// A day of growing older (see [`lc_agents::life::age_one_day`]):
    /// birthdays, school starts and leavers, retirements, births and
    /// deaths. School leavers take a job in town wherever a finished
    /// building has room for one more worker, before newcomers (who come
    /// only for jobs left open; where the town now has more workers than
    /// its firms want, some households move away). Leavers who find no
    /// room move away to look for work elsewhere, as young people leave
    /// small towns. Children who start school go to the nearest school for
    /// their age.
    fn age_people(&mut self) {
        let day = self.day();
        let mut rng = lc_network::rng::Rng::new(
            self.seed ^ 0x4147_4549_4E47 ^ day.wrapping_mul(0x2545_F491_4F6C_DD1D),
        );
        let away = |c: &City| c.population.p_away.iter().filter(|&&a| a).count();
        let away_before = away(self);
        let residents_before = self.population.person_count() as u32;
        let mut aged = lc_agents::life::age_one_day(&mut self.population, &mut rng);
        self.follow_trips(&aged.map, residents_before);
        // Pupils finish a rung only at a school that teaches it.
        if !aged.graduates.is_empty() {
            let teaches: std::collections::BTreeMap<NodeId, Public> = self
                .land
                .buildings
                .iter()
                .filter_map(|b| {
                    let kind = b.public.filter(|k| k.is_school())?;
                    Some((self.land.parcels[b.parcel as usize].node, kind))
                })
                .collect();
            for &(p, rung, school) in &aged.graduates {
                if teaches.get(&school) == Some(&school_teaching(rung)) {
                    let e = &mut self.population.p_education[p as usize];
                    *e = (*e).max(rung);
                }
            }
        }
        // School leavers look for work in town; those who find none move
        // away to look elsewhere.
        let mut hired = vec![false; aged.leavers.len()];
        if !aged.leavers.is_empty() {
            let mut vacant = self.vacant_jobs_at(self.now);
            for &p in &aged.leavers {
                let total: f32 = vacant.iter().map(|v| v.max(0.0).floor()).sum();
                if total < 1.0 {
                    break;
                }
                let mut x = (rng.unit_f64() * total as f64) as f32;
                let mut job = 0;
                for (i, v) in vacant.iter().enumerate() {
                    let v = v.max(0.0).floor();
                    if x < v {
                        job = i;
                        break;
                    }
                    x -= v;
                }
                vacant[job] -= 1.0;
                let pop = &mut self.population;
                pop.p_role[p as usize] = lc_agents::Role::Worker;
                pop.p_work[p as usize] = Some(job as NodeId);
                // Their pay joins their household's: more for more schooling.
                let h = pop.p_household[p as usize] as usize;
                pop.hh_income[h] += pop.p_education[p as usize].wage();
            }
            for (k, &p) in aged.leavers.iter().enumerate() {
                hired[k] = self.population.p_role[p as usize] == lc_agents::Role::Worker;
            }
            let mut gone = vec![false; self.population.person_count()];
            for (k, &p) in aged.leavers.iter().enumerate() {
                gone[p as usize] = !hired[k];
            }
            if gone.iter().any(|&g| g) {
                let before = self.population.person_count() as u32;
                let map = self.population.remove_people(&gone);
                self.follow_trips(&map, before);
                aged.changed = aged
                    .changed
                    .iter()
                    .filter_map(|&p| map[p as usize])
                    .collect();
            }
        }
        // New pupils need a school, and those moving up a new one.
        if aged.new_pupils > 0 || !aged.graduates.is_empty() {
            let fallback = self.schools().first().map(|s| s.0);
            let pop = &mut self.population;
            for p in 0..pop.person_count() {
                if pop.p_role[p] == lc_agents::Role::Student && pop.p_school[p].is_none() {
                    pop.p_school[p] = fallback;
                }
            }
            self.assign_schools();
        }
        // Everyone whose day changed plans it afresh.
        for &p in &aged.changed {
            self.population.plan_person(p, &mut rng);
        }
        // Commuters are traded one for one: for each resident who no
        // longer drives out (retired, died or moved away), one who drove
        // in from the region stops coming, and the job is the town's again.
        let stopped = away_before.saturating_sub(away(self));
        if stopped > 0 {
            let keep = self.incommuters.len().saturating_sub(stopped);
            self.incommuters.truncate(keep);
            let last = (self.population.person_count() + keep) as u32;
            self.trips.retain(|t| t.person < last);
        }
    }

    /// Moves yesterday's trips to their travellers' new ids after people
    /// came or went (`map`: each of the `residents_before` residents' new
    /// id, `None` for those who left), dropping the trips of those who
    /// left. In-commuters' trips are numbered after the residents.
    fn follow_trips(&mut self, map: &[Option<u32>], residents_before: u32) {
        let residents_after = self.population.person_count() as u32;
        self.trips.retain_mut(|t| {
            if t.person >= residents_before {
                t.person = t.person - residents_before + residents_after;
                return true;
            }
            match map[t.person as usize] {
                Some(p) => {
                    t.person = p;
                    true
                }
                None => false,
            }
        });
    }

    /// Takes down buildings of homes that have stood empty for
    /// [`ABANDON_DAYS`]. Households count at the street corner they live
    /// on, so at each corner they fill its finished homes newest first,
    /// and a building none of them fills stands empty. Only buildings
    /// holding nothing but homes come down: shops and offices below keep
    /// a building in use. Returns how many came down.
    fn take_down_empty(&mut self) -> u32 {
        let n = self.network.node_count();
        let now = self.now;
        let today = self.day() as u32;
        let mut households = vec![0f32; n];
        for &h in &self.population.hh_home {
            households[h as usize] += 1.0;
        }
        let land = &self.land;
        let h = Use::Housing.index();
        // Finished buildings of homes only, newest first at each corner.
        let mut homes: Vec<usize> = (0..land.buildings.len())
            .filter(|&b| {
                let b = &land.buildings[b];
                b.public.is_none()
                    && b.ready_by(now)
                    && b.floor_m2[h] > 0.0
                    && b.floor_m2[h] >= b.total_floor_m2()
            })
            .collect();
        homes.sort_by_key(|&b| {
            let b = &land.buildings[b];
            (
                land.parcels[b.parcel as usize].node,
                std::cmp::Reverse(b.ready_ms()),
                b.parcel,
            )
        });
        // Buildings with homes and some other use count as lived in.
        for b in &land.buildings {
            if b.public.is_none() && b.floor_m2[h] > 0.0 && b.floor_m2[h] < b.total_floor_m2() {
                let node = land.parcels[b.parcel as usize].node as usize;
                households[node] = (households[node] - b.units(Use::Housing)).max(0.0);
            }
        }
        let mut empty = std::collections::BTreeSet::new();
        for &b in &homes {
            let b = &land.buildings[b];
            let node = land.parcels[b.parcel as usize].node as usize;
            if households[node] > 0.0 {
                households[node] -= b.units(Use::Housing);
            } else {
                empty.insert(b.parcel);
            }
        }
        self.empty_since.retain(|p, _| empty.contains(p));
        let mut gone = Vec::new();
        for p in empty {
            let since = *self.empty_since.entry(p).or_insert(today);
            if today >= since + ABANDON_DAYS {
                gone.push(p);
            }
        }
        for &p in &gone {
            self.land.clear(p as usize);
            self.empty_since.remove(&p);
        }
        gone.len() as u32
    }

    /// Households move away when the town has fewer jobs than people
    /// working in it: as firms leave, those who drive in lose their jobs
    /// in proportion, and the households whose work went with them leave
    /// too, up to [`LEAVE_SHARE_PER_DAY`] of households a day (a share of
    /// that each round): those least served by schools and clinics
    /// within a walk first (see [`served`]), in an order jittered by the
    /// city's seed (see [`LEAVE_JITTER`]). Their homes
    /// stand empty. Returns how many households left.
    fn move_out(&mut self, loc: &Location, round: u64) -> u32 {
        let pop = &self.population;
        let households = pop.household_count();
        if households == 0 || self.base_jobs == 0 {
            return 0;
        }
        // Jobs held in town, by residents and by people driving in.
        let held = self.local_jobs_held().count() as f32;
        let excess = held - self.job_demand().iter().sum::<f32>();
        if excess < 1.0 {
            return 0;
        }
        // Firms let go of people who drive in from other towns as readily
        // as of residents.
        let in_share = self.incommuters.len() as f32 / held;
        let drop_in = ((excess * in_share).round() as usize).min(self.incommuters.len());
        self.incommuters.truncate(self.incommuters.len() - drop_in);
        let excess = excess - drop_in as f32;
        let pop = &self.population;
        let most = (households as f32 * LEAVE_SHARE_PER_DAY / DEVELOP_HOURS.len() as f32).ceil();
        let count = (excess / self.workers_per_household()).ceil().min(most) as usize;
        // Households with someone working in town, in a seeded order.
        let mut with_work = vec![false; households];
        for (p, w) in pop.p_work.iter().enumerate() {
            if w.is_some() && !pop.p_away[p] {
                with_work[pop.p_household[p] as usize] = true;
            }
        }
        // Families with a school and clinic within a walk stay longest:
        // households leave in order of how well they are served, with a
        // seeded jitter so neighbours do not all go together.
        let mut rng = lc_network::rng::Rng::new(
            self.seed ^ 0x4C45_4156 ^ self.day().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ round,
        );
        let mut candidates: Vec<(f32, usize)> = (0..households)
            .filter(|&h| with_work[h])
            .map(|h| {
                let jitter = rng.below(1_000) as f32 / 1_000.0;
                (
                    served(loc, pop.hh_home[h] as usize) + LEAVE_JITTER * jitter,
                    h,
                )
            })
            .collect();
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut leaving = vec![false; households];
        for &(_, h) in candidates.iter().take(count) {
            leaving[h] = true;
        }
        let residents_before = self.population.person_count() as u32;
        let incommuters = self.incommuters.len() as u32;
        let map = self.population.remove_households(&leaving);
        let gone = map.iter().filter(|p| p.is_none()).count() as u32;
        // Trips of in-commuters who lost their jobs go too.
        self.trips
            .retain(|t| t.person < residents_before + incommuters);
        // Yesterday's trips follow their travellers to their new ids;
        // in-commuters' trips are numbered after the residents.
        self.trips.retain_mut(|t| match map.get(t.person as usize) {
            Some(Some(p)) => {
                t.person = *p;
                true
            }
            Some(None) => false,
            None => {
                t.person -= gone;
                true
            }
        });
        count.min(candidates.len()) as u32
    }

    /// Floor space developers build for, per use. Housing anticipates the
    /// workforce the jobs will draw (see [`City::workers_per_household`]) plus 5%
    /// vacancy, but only as far as newcomers can fill it within
    /// [`LEASE_UP_DAYS`] at today's pace: nobody builds a town for
    /// thousands that will stand empty for months. Export firms take space
    /// at the same pace, as the workers they need arrive.
    /// Households the town's jobs could support, or the households it
    /// has if more.
    pub fn housing_target(&self) -> f32 {
        let total_jobs: f32 = self.job_demand().iter().sum();
        let have = self.population.household_count() as f32;
        have.max(total_jobs / self.workers_per_household())
    }

    /// Moves the housing rent level (see `Market::rent_level`) one
    /// development round (see [`DEVELOP_HOURS`]), counting homes finished
    /// by `t_ms`:
    /// up [`RENT_DRIFT`] while under [`TIGHT_VACANCY`] of homes stand
    /// empty and the jobs could support more households than there are
    /// homes, down while over [`SLACK_VACANCY`] stand empty, never below
    /// 1 (oversupply already lowers rents through scarcity) or above
    /// [`MAX_RENT_LEVEL`].
    fn update_rent_level(&mut self, t_ms: SimTime) {
        let n = self.network.node_count();
        let homes: f32 = self
            .land
            .units_by_node_ready(Use::Housing, n, t_ms)
            .iter()
            .sum();
        // Only whole empty homes can take a household (see
        // [`City::move_in`]): a house built a little over two homes' size
        // houses two, and its spare room is no home to let.
        let (ordinary, large) = self.vacant_homes_by_size_at(t_ms);
        let empty: f32 = ordinary
            .iter()
            .chain(&large)
            .map(|h| h.max(0.0).floor())
            .sum();
        // A town with jobs waiting and no home yet is as tight as a
        // market gets: rents climb until a first house pays.
        let vacancy = if homes < 1.0 { 0.0 } else { empty / homes };
        let short = self.housing_target() > homes;
        let level = &mut self.market.rent_level[Use::Housing.index()];
        if vacancy < TIGHT_VACANCY && short {
            *level = (*level * (1.0 + RENT_DRIFT)).min(MAX_RENT_LEVEL);
        } else if vacancy > SLACK_VACANCY {
            *level = (*level * (1.0 - RENT_DRIFT)).max(1.0);
        }
    }

    /// Homes finished by the end of today (today's growth runs through
    /// the day after the clock's midnight), and the share of them
    /// standing empty.
    pub fn home_vacancy(&self) -> (f32, f32) {
        let n = self.network.node_count();
        let end_of_today = (self.day() + 1) * MS_PER_DAY;
        let homes: f32 = self
            .land
            .units_by_node_ready(Use::Housing, n, end_of_today)
            .iter()
            .sum();
        let have = self.population.household_count() as f32;
        (homes, (1.0 - have / homes.max(1.0)).max(0.0))
    }

    /// Households with at least [`RICH_INCOME`].
    pub fn rich_households(&self) -> f32 {
        self.population
            .hh_income
            .iter()
            .filter(|&&i| i >= RICH_INCOME)
            .count() as f32
    }

    /// Share of households who are rich, or [`RICH_SHARE`] until 100
    /// have moved in.
    pub fn rich_share(&self) -> f32 {
        let households = self.population.household_count();
        if households < 100 {
            RICH_SHARE
        } else {
            self.rich_households() / households as f32
        }
    }

    /// Large homes wanted: the rich households who live here, and the
    /// rich among those who will move in within [`LEASE_UP_DAYS`], with
    /// the same 5% between tenants as ordinary homes.
    pub fn large_home_demand(&self) -> f32 {
        let have = self.population.household_count() as f32;
        let coming = (self
            .housing_target()
            .min(have + self.arrivals_per_day() * LEASE_UP_DAYS)
            - have)
            .max(0.0);
        (self.rich_households() + coming * self.rich_share()) * 1.05
    }

    /// Share of households (outside large homes) who want a house rather
    /// than a flat: families with children who keep a car, for whom a
    /// yard and a drive beat a flat by the shops. Singles, couples and
    /// families without a car take flats. A town where few need a
    /// car, such as one along a frequent tram, wants flats. Until 100
    /// households have moved in, [`HOUSE_SHARE`].
    pub fn house_demand_share(&self) -> f32 {
        let pop = &self.population;
        let households = pop.household_count();
        if households < 100 {
            return HOUSE_SHARE;
        }
        let mut children = vec![false; households];
        for (&h, &age) in pop.p_household.iter().zip(&pop.p_age) {
            if age < CHILD_AGE {
                children[h as usize] = true;
            }
        }
        let (mut ordinary, mut want) = (0u32, 0u32);
        for ((&kids, &income), &cars) in children.iter().zip(&pop.hh_income).zip(&pop.hh_cars) {
            if income >= RICH_INCOME {
                continue;
            }
            ordinary += 1;
            want += u32::from(kids && cars > 0);
        }
        want as f32 / ordinary.max(1) as f32
    }

    /// Market conditions developers see today: floor demand per use and
    /// the demand for large homes.
    pub fn market_today(&self) -> Market {
        Market {
            demand_m2: self.floor_demand(),
            large_home_demand: self.large_home_demand(),
            house_demand_share: self.house_demand_share(),
            ..self.market.clone()
        }
    }

    /// Floor area wanted per use. Ordinary housing leaves out the rich
    /// households a large home already houses or will (see
    /// [`City::large_home_demand`]).
    pub fn floor_demand(&self) -> [f32; 5] {
        let have = self.population.household_count() as f32;
        let target = self.housing_target();
        let large_homes: f32 = self
            .land
            .buildings
            .iter()
            .filter(|b| b.has_large_homes())
            .map(|b| b.units(Use::Housing))
            .sum();
        let in_large = large_homes.min(self.large_home_demand() / 1.05);
        // Homes are built only for the households coming soon, so few
        // stand empty. Work space is built for at least a first street's
        // worth of newcomers: a new town's first arrivals are few, too few
        // to fill one block of offices, and with no room for jobs no one
        // would come.
        let ahead = self.arrivals_per_day() * LEASE_UP_DAYS;
        let households = target.min(have + ahead);
        let share = if target > 0.0 {
            target.min(have + ahead.max(FIRST_BUILD_AHEAD)) / target
        } else {
            1.0
        };
        let jobs = self.jobs_with_base(self.base_jobs as f32 * share);
        let mut m2 = [0.0; 5];
        m2[Use::Housing.index()] =
            (households - in_large).max(0.0) * 1.05 * Use::Housing.m2_per_unit();
        for u in [Use::Retail, Use::Office, Use::Workshop] {
            m2[u.index()] = jobs[u.index()] * u.m2_per_unit();
        }
        m2
    }

    /// Points flexible destinations at real buildings: shops and food at
    /// retail floor space, errands at offices and civic buildings.
    /// Leisure (parks and plazas) is left as configured.
    pub fn refresh_opportunities(&mut self) {
        // Nobody shops or works in a building still going up.
        self.refresh_opportunities_at(self.now);
    }

    /// As [`City::refresh_opportunities`], counting only buildings
    /// finished by `t_ms`: a shop opens when it is built.
    pub fn refresh_opportunities_at(&mut self, t_ms: SimTime) {
        let n = self.network.node_count();
        let to_list = |v: Vec<f32>| -> Vec<(u32, f32)> {
            v.into_iter()
                .enumerate()
                .filter(|(_, a)| *a > 0.0)
                .map(|(i, a)| (i as u32, a))
                .collect()
        };
        let retail = self.land.floor_by_node_ready(Use::Retail, n, t_ms);
        if retail.iter().any(|&a| a > 0.0) {
            self.opportunities.shop = to_list(retail.clone());
            self.opportunities.eat = to_list(retail);
        }
        let office = self.land.floor_by_node_ready(Use::Office, n, t_ms);
        // Schools take pupils, not errands or visitors; libraries, clinics
        // and halls take both.
        let mut schools = vec![0f32; n];
        for kind in lc_land::SCHOOLS {
            for (s, a) in schools
                .iter_mut()
                .zip(self.land.public_floor_by_node(kind, n))
            {
                *s += a;
            }
        }
        let civic: Vec<f32> = self
            .land
            .floor_by_node_ready(Use::Civic, n, t_ms)
            .into_iter()
            .zip(schools)
            .map(|(c, s)| (c - s).max(0.0))
            .collect();
        let errand: Vec<f32> = office
            .iter()
            .zip(&civic)
            .map(|(a, b)| a * 0.2 + b)
            .collect();
        if errand.iter().any(|&a| a > 0.0) {
            self.opportunities.errand = to_list(errand);
        }
        // Leisure: going out (cafes, bars, cinemas: retail floor), sport,
        // libraries and halls (civic), and visiting friends at home.
        let homes = self.land.units_by_node_ready(Use::Housing, n, t_ms);
        let retail = self.land.floor_by_node_ready(Use::Retail, n, t_ms);
        // Parks: a walk, a game of football, a bench in the sun.
        let parks = self.land.park_m2_by_node(n);
        let leisure: Vec<f32> = retail
            .iter()
            .zip(&civic)
            .zip(&homes)
            .zip(&parks)
            .map(|(((r, c), h), p)| r * 0.01 + c * 0.01 + 0.3 * h + PARK_VISITS_PER_M2 * p)
            .collect();
        if leisure.iter().any(|&a| a > 0.0) {
            self.opportunities.leisure = to_list(leisure);
        }
    }

    /// Vacant homes per node: housing units in finished buildings minus
    /// households living there. Homes still under construction take
    /// nobody (see [`lc_land::Building::ready_by`]).
    pub fn vacant_homes(&self) -> Vec<f32> {
        self.vacant_homes_at(self.now)
    }

    /// Vacant homes per node in buildings finished by time `t_ms`: nobody
    /// moves into a building site.
    pub fn vacant_homes_at(&self, t_ms: SimTime) -> Vec<f32> {
        let (ordinary, large) = self.vacant_homes_by_size_at(t_ms);
        ordinary.iter().zip(large).map(|(a, b)| a + b).collect()
    }

    /// Vacant ordinary and large homes per node (see
    /// [`City::vacant_homes`]). At each node rich households (see
    /// [`RICH_INCOME`]) are taken to fill its large homes first.
    pub fn vacant_homes_by_size(&self) -> (Vec<f32>, Vec<f32>) {
        self.vacant_homes_by_size_at(self.now)
    }

    /// As [`City::vacant_homes_by_size`], in buildings finished by `t_ms`.
    pub fn vacant_homes_by_size_at(&self, t_ms: SimTime) -> (Vec<f32>, Vec<f32>) {
        let n = self.network.node_count();
        let mut large = self.land.large_homes_by_node_ready(n, t_ms);
        let mut ordinary: Vec<f32> = self
            .land
            .units_by_node_ready(Use::Housing, n, t_ms)
            .iter()
            .zip(&large)
            .map(|(all, l)| all - l)
            .collect();
        let mut rich = vec![0.0f32; n];
        for (&home, &income) in self
            .population
            .hh_home
            .iter()
            .zip(&self.population.hh_income)
        {
            if income >= RICH_INCOME {
                rich[home as usize] += 1.0;
            }
        }
        for &home in &self.population.hh_home {
            ordinary[home as usize] -= 1.0;
        }
        for i in 0..n {
            let in_large = rich[i].min(large[i]);
            large[i] -= in_large;
            ordinary[i] += in_large;
        }
        (ordinary, large)
    }

    /// Vacant jobs per node: workplace units in finished buildings minus
    /// workers employed there.
    pub fn vacant_jobs(&self) -> Vec<f32> {
        self.vacant_jobs_at(self.now)
    }

    /// Vacant jobs per node in buildings finished by time `t_ms`.
    pub fn vacant_jobs_at(&self, t_ms: SimTime) -> Vec<f32> {
        let n = self.network.node_count();
        let mut v = vec![0f32; n];
        for u in [Use::Retail, Use::Office, Use::Workshop, Use::Civic] {
            for (a, b) in v.iter_mut().zip(self.land.units_by_node_ready(u, n, t_ms)) {
                *a += b;
            }
        }
        for w in self.local_jobs_held() {
            v[w as usize] -= 1.0;
        }
        v
    }

    /// Jobs in town that are held, one node per worker: residents who
    /// work here and people who drive in from other towns.
    pub fn local_jobs_held(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.population
            .local_jobs()
            .chain(self.incommuters.iter().map(|&(_, job)| job))
    }

    /// Where roads leave town for the rest of the region: in each of
    /// eight directions from the middle of the streets, the farthest
    /// street corner, preferring avenues and faster roads where there are
    /// any. Sorted; empty without streets.
    pub fn gateways(&self) -> Vec<NodeId> {
        let g = &self.network;
        let pos = g.positions();
        let mut car = Vec::new();
        let mut fast = Vec::new();
        for a in 0..g.node_count() as NodeId {
            let roads: Vec<StreetKind> = g
                .edge_range(a)
                .filter(|&e| g.edge(e).modes.contains(Modes::CAR))
                .map(|e| StreetKind::of_edge(g.edge(e)))
                .collect();
            if !roads.is_empty() {
                car.push(a);
                if roads.iter().any(|k| *k != StreetKind::Local) {
                    fast.push(a);
                }
            }
        }
        if car.len() < 2 {
            return Vec::new();
        }
        let n = car.len() as f32;
        let mid = car.iter().fold([0.0f32; 2], |m, &a| {
            [m[0] + pos[a as usize][0] / n, m[1] + pos[a as usize][1] / n]
        });
        let from_mid = |a: NodeId| {
            let p = pos[a as usize];
            (
                (p[0] - mid[0]).hypot(p[1] - mid[1]),
                (p[1] - mid[1]).atan2(p[0] - mid[0]),
            )
        };
        let pool = if fast.len() >= 2 { &fast } else { &car };
        let reach = pool.iter().map(|&a| from_mid(a).0).fold(0.0, f32::max);
        let mut best: [Option<(f32, NodeId)>; GATEWAY_SECTORS] = [None; GATEWAY_SECTORS];
        for &a in pool {
            let (r, phi) = from_mid(a);
            if r < 0.5 * reach {
                continue;
            }
            let turn = (phi / std::f32::consts::TAU + 1.0).fract();
            let s = ((turn * GATEWAY_SECTORS as f32) as usize).min(GATEWAY_SECTORS - 1);
            if best[s].is_none_or(|(br, ba)| r > br || (r == br && a < ba)) {
                best[s] = Some((r, a));
            }
        }
        let mut out: Vec<NodeId> = best.iter().flatten().map(|&(_, a)| a).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Today's drives of the people from other towns who work here: in by
    /// their road into town between 06:30 and 09:00, and out again after
    /// a working day of 8 to 9 hours. Each is one car trip from the edge of
    /// town, numbered after the residents.
    fn incommuter_trips(&self, q: &mut ChQuery, day_seed: u64) -> Vec<Trip> {
        use lc_agents::{ActivityKind, TravelMode};
        const MIN: u64 = 60_000;
        let residents = self.population.person_count() as u32;
        let mut trips = Vec::with_capacity(2 * self.incommuters.len());
        for (k, &(gate, job)) in self.incommuters.iter().enumerate() {
            let Some(ms) = q.distance(gate, job) else {
                continue;
            };
            let mut rng = lc_network::rng::Rng::new(
                day_seed ^ 0x1C0_77E5 ^ (k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15),
            );
            let arrive_edge = 390 * MIN + rng.below(150) * MIN;
            let leave_job = arrive_edge + ms + 480 * MIN + rng.below(60) * MIN;
            let person = residents + k as u32;
            for (from, to, depart, purpose) in [
                (gate, job, arrive_edge, ActivityKind::Work),
                (job, gate, leave_job, ActivityKind::Home),
            ] {
                trips.push(Trip {
                    person,
                    from,
                    to,
                    depart,
                    mode: TravelMode::Car,
                    expected_ms: ms,
                    purpose,
                });
            }
        }
        trips
    }

    /// Sends some of the workers from `first` on (newcomers) to jobs in
    /// other towns, and brings in as many people from other towns to take
    /// the jobs they leave (see [`City::regional_share`]).
    fn trade_commuters(&mut self, first: usize) {
        let gates = self.gateways();
        if gates.is_empty() || self.regional_share <= 0.0 {
            return;
        }
        for i in first..self.population.person_count() {
            let pop = &self.population;
            let hh = pop.p_household[i] as usize;
            if pop.p_role[i] != lc_agents::Role::Worker
                || pop.p_work[i].is_none()
                || pop.hh_cars[hh] == 0
            {
                continue;
            }
            // Each person's own stream: the same people commute out
            // however many arrive together.
            let mut rng = lc_network::rng::Rng::new(
                self.seed ^ 0xA3A7_C0DE ^ (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15),
            );
            if rng.unit_f64() >= self.regional_share {
                continue;
            }
            let out = gates[rng.below(gates.len() as u64) as usize];
            if let Some(job) = self.population.work_away(i as u32, out) {
                let gate_in = gates[rng.below(gates.len() as u64) as usize];
                self.incommuters.push((gate_in, job));
            }
        }
    }

    /// One day of growth, hour by hour: the clock moves to the start of
    /// the next day; developers decide what to build in [`DEVELOP_HOURS`],
    /// each round followed by crews breaking ground over the next three
    /// hours; each building goes up over a few hours ([`build_ms`]), and
    /// every hour households move in where finished buildings have both
    /// vacant homes and vacant jobs. Arrivals are capped at
    /// [`City::arrivals_per_day`], spread evenly over the day. Returns
    /// households that arrived.
    pub fn grow_day(&mut self, develop_share: f64) -> u32 {
        self.now = (self.day() + 1) * MS_PER_DAY;
        self.grow_through_today(develop_share)
    }

    /// Today's growth, hour by hour (see [`City::grow_day`]), without
    /// moving the clock. Returns households that arrived.
    fn grow_through_today(&mut self, develop_share: f64) -> u32 {
        let midnight = self.day() * MS_PER_DAY;
        self.arrivals_today.clear();
        let mut loc = None;
        let mut arrived = 0u32;
        for hour in 0..GROWTH_STEPS_PER_DAY {
            if let Some(round) = DEVELOP_HOURS.iter().position(|&h| h == hour) {
                // Each round reads accessibility afresh, and a few
                // households rethink their cars.
                self.apply_policies();
                let l = self.location();
                self.appeal = self.measure_appeal(&l);
                self.update_rent_level(midnight + hour * MS_PER_HOUR);
                self.move_up(&l, midnight + hour * MS_PER_HOUR);
                self.reconsider_cars(&l);
                let workers = self
                    .population
                    .p_work
                    .iter()
                    .filter(|w| w.is_some())
                    .count();
                let openings = self.job_demand().iter().sum::<f32>() - workers as f32;
                let draw = self.measure_draw(&l);
                if round == 0 {
                    self.age_people();
                    self.grow_economy(openings, draw);
                    self.take_down_empty();
                    self.keep_books();
                }
                self.move_out(&l, round as u64);
                self.break_ground(&l, develop_share, round as u64);
                loc = Some(l);
            }
            let l = match &loc {
                Some(l) => l,
                None => loc.insert(self.location()),
            };
            // Arrivals so far may not pass the day's cap pro rata.
            let cap = self.arrivals_per_day();
            let allowed = (cap * (hour + 1) as f32 / GROWTH_STEPS_PER_DAY as f32).floor() as u32;
            let end = midnight + (hour + 1) * MS_PER_HOUR;
            let l = l.clone();
            let came = self.move_in(&l, end, allowed.saturating_sub(arrived), hour);
            if came.households > 0 {
                self.arrivals_today.push(came);
            }
            arrived += came.households;
        }
        self.refresh_opportunities_at(midnight + MS_PER_DAY);
        arrived
    }

    /// One development round, `round` of today: developers consider
    /// `share` of parcels (and every empty lot next to a building) and
    /// schedule what they build, each crew starting at its own minute in
    /// the three hours after the round.
    fn break_ground(&mut self, loc: &Location, share: f64, round: u64) {
        let day = self.day();
        let before: Vec<bool> = self
            .land
            .buildings
            .iter()
            .map(|b| b.built_day as u64 == day && b.build_ms > 0)
            .collect();
        self.market = self.market_today();
        // Round 0 keeps the seed a whole day's round had.
        let seed = self.seed
            ^ 0xDE5E_1095
            ^ day.wrapping_mul(0x2545_F491_4F6C_DD1D)
            ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        lc_land::develop(
            &mut self.land,
            loc,
            &self.build_rules,
            &self.market,
            share,
            day as u32,
            seed,
        );
        let first = DEVELOP_HOURS[round as usize] * 60;
        for (i, b) in self.land.buildings.iter_mut().enumerate() {
            // New this round: built today and not yet given a schedule.
            let fresh = b.public.is_none()
                && b.built_day as u64 == day
                && b.build_ms == 0
                && !before.get(i).copied().unwrap_or(false);
            if !fresh {
                continue;
            }
            let mut rng = lc_network::rng::Rng::new(
                seed ^ (b.parcel as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9),
            );
            let minute = first + rng.below(180);
            b.start_ms = (minute * 60_000) as u32;
            b.build_ms = build_ms(b.floors);
        }
    }

    /// Up to `max` households move in, into homes in buildings finished
    /// by `t_ms`, where there are jobs for them in finished buildings.
    fn move_in(&mut self, loc: &Location, t_ms: SimTime, max: u32, hour: u64) -> Arrival {
        // Midnight at the end of the day stays in this day: 24:00.
        let at_ms = (t_ms - self.day() * MS_PER_DAY) as u32;
        let first_household = self.population.household_count() as u32;
        let none = Arrival {
            at_ms,
            households: 0,
            people: 0,
            first_household,
        };
        if max == 0 {
            return none;
        }
        let (homes, large_homes) = self.vacant_homes_by_size_at(t_ms);
        let jobs = self.vacant_jobs_at(t_ms);
        // Only whole vacant units can take a household or a worker.
        let whole = |v: &[f32]| v.iter().map(|h| h.max(0.0).floor()).sum::<f32>();
        let (free_homes, free_large) = (whole(&homes), whole(&large_homes));
        // Empty office space hires nobody: openings are the jobs firms
        // need (see [`City::job_demand`]) that are not yet filled, as far
        // as there is room for them.
        let workers = self
            .population
            .p_work
            .iter()
            .filter(|w| w.is_some())
            .count() as f32;
        let openings = self.job_demand().iter().sum::<f32>() - workers;
        let free_jobs: f32 = jobs
            .iter()
            .map(|j| j.max(0.0).floor())
            .sum::<f32>()
            .min(openings.max(0.0));
        let arrivals = (free_homes + free_large)
            .min(free_jobs / self.workers_per_household())
            .min(max as f32)
            .floor();
        // Newcomers are rich in the usual share (see [`RICH_SHARE`]): the
        // rich take free large homes first, everyone else ordinary ones.
        let rich = (arrivals * RICH_SHARE).round();
        let rich_large = rich.min(free_large);
        let others = (arrivals - rich_large).min(free_homes);
        let rich_ordinary = (rich - rich_large).min(others);
        let batches = [
            (others - rich_ordinary, &homes, 0.0, RICH_INCOME),
            (rich_ordinary, &homes, RICH_INCOME, 0.0),
            (rich_large, &large_homes, RICH_INCOME, 0.0),
        ];
        let total = rich_large + others;
        if total < 1.0 {
            return none;
        }
        let first = self.population.person_count();
        let day_seed = self.seed
            ^ 0x6A09_E667
            ^ self.day().wrapping_mul(0xBB67_AE85_84CA_A73B)
            ^ hour.wrapping_mul(0x3C6E_F372_FE94_F82B);
        for (i, (count, vacant, min_income, max_income)) in batches.into_iter().enumerate() {
            if count < 1.0 {
                continue;
            }
            // Newcomers prefer homes with good access to jobs, and with a
            // school and clinic within a walk (see [`SERVICE_PULL`]).
            let spec = lc_agents::PopulationSpec {
                min_income,
                max_income,
                households: count as u32,
                homes: vacant
                    .iter()
                    .enumerate()
                    .filter(|(_, h)| **h >= 1.0)
                    .map(|(i, h)| {
                        let pull = 1.0 + SERVICE_PULL * served(loc, i);
                        (i as u32, h * (0.5 + loc.household_jobs(i)) * pull)
                    })
                    .collect(),
                jobs: jobs
                    .iter()
                    .enumerate()
                    .filter(|(_, j)| **j >= 1.0)
                    .map(|(i, j)| (i as u32, *j))
                    .collect(),
                schools: self.schools(),
                car_need: (0..self.network.node_count())
                    .map(|i| loc.car_dependence(i))
                    .collect(),
            };
            let seed = day_seed ^ (i as u64).wrapping_mul(0x5249_4348);
            let newcomers = lc_agents::generate(&spec, seed);
            self.population.extend(newcomers);
        }
        self.trade_commuters(first);
        self.assign_schools();
        Arrival {
            at_ms,
            households: total as u32,
            people: (self.population.person_count() - first) as u32,
            first_household,
        }
    }

    /// Rich households living in ordinary homes move into the large homes
    /// standing empty in buildings finished by `t_ms`, the best-connected
    /// first.
    fn move_up(&mut self, loc: &Location, t_ms: SimTime) {
        let (_, mut large) = self.vacant_homes_by_size_at(t_ms);
        let mut free: Vec<usize> = (0..large.len()).filter(|&i| large[i] >= 1.0).collect();
        if free.is_empty() {
            return;
        }
        free.sort_by(|&a, &b| {
            loc.household_jobs(b)
                .total_cmp(&loc.household_jobs(a))
                .then(a.cmp(&b))
        });
        let n = self.network.node_count();
        // Large homes at each node not yet taken by its own rich households.
        let mut spare = self.land.large_homes_by_node_ready(n, t_ms);
        let pop = &self.population;
        let mut moves = Vec::new();
        let mut next = 0;
        for (h, (&home, &income)) in pop.hh_home.iter().zip(&pop.hh_income).enumerate() {
            if income < RICH_INCOME {
                continue;
            }
            let home = home as usize;
            if spare[home] >= 1.0 {
                // Already in one of its node's large homes.
                spare[home] -= 1.0;
                continue;
            }
            while next < free.len() && large[free[next]] < 1.0 {
                next += 1;
            }
            let Some(&to) = free.get(next) else { break };
            large[to] -= 1.0;
            spare[to] -= 1.0;
            moves.push((h as u32, to as u32));
        }
        self.population.move_households(&moves);
    }

    /// Each day a few households (about one in fifty: when a car wears
    /// out, a job changes, a child arrives) decide afresh how many cars to
    /// own, given how much their home needs one. A new tram line or a
    /// parking charge thins car ownership along it over the months after.
    pub fn reconsider_cars(&mut self, loc: &Location) {
        let day = self.day();
        let pop = &mut self.population;
        let mut size = vec![0u32; pop.household_count()];
        for &h in &pop.p_household {
            size[h as usize] += 1;
        }
        for (h, &members) in size.iter().enumerate() {
            // Each household's own stream: independent of thread count and
            // of how many households there are.
            let mut rng = lc_network::rng::Rng::new(
                self.seed
                    ^ 0xCA25_0000
                    ^ day.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    ^ (h as u64).wrapping_mul(0xD1B5_4A32_D192_ED03),
            );
            if rng.below(RECONSIDER_CARS_EVERY) != 0 {
                continue;
            }
            let need = loc.car_dependence(pop.hh_home[h] as usize);
            pop.hh_cars[h] = lc_agents::cars_for(pop.hh_income[h], members, need, &mut rng);
        }
    }

    /// School places: civic buildings, else wherever schools already are.
    fn schools(&self) -> Vec<(u32, f32)> {
        let n = self.network.node_count();
        let civic: Vec<(u32, f32)> = self
            .land
            .floor_by_node(Use::Civic, n)
            .into_iter()
            .enumerate()
            .filter(|(_, a)| *a > 0.0)
            .map(|(i, a)| (i as u32, a))
            .collect();
        if !civic.is_empty() {
            return civic;
        }
        let mut seen: Vec<u32> = self.population.p_school.iter().flatten().copied().collect();
        seen.sort_unstable();
        seen.dedup();
        if seen.is_empty() {
            seen.push((n / 2) as u32);
        }
        seen.into_iter().map(|s| (s, 1.0)).collect()
    }

    /// Lays the land out as lots along every street with frontage (see
    /// [`lc_land::lots`]): narrow lots facing the street right behind the
    /// sidewalk, so buildings can stand side by side.
    ///
    /// Only the land near what changed since the last layout is cut
    /// afresh (see [`City::laid_out`]): lots further than a deep lot and
    /// its yard from any street or station that came, went or changed
    /// stay exactly as they are, built or not. Near the change, built
    /// lots stay where they are unless a street now runs through the
    /// building, so a new alley through a block takes just the strip it
    /// needs, and new lots are fitted round everything that stays.
    /// Returns how many buildings were demolished.
    pub fn lay_out_lots(&mut self) -> usize {
        let sides = street_sides(&self.network);
        let pos = self.network.positions();
        let params = lc_land::LotParams::default();
        let now = LaidOut::of(pos, &sides, self.sited_station_footprints());
        let zone = self
            .laid_out
            .as_ref()
            .map(|before| before.changes(&now, &params));
        self.laid_out = Some(now);
        let old: Vec<(lc_land::Lot, f32, bool)> = self
            .land
            .parcels
            .iter()
            .enumerate()
            .filter(|(_, p)| p.depth_m > 0.0)
            .map(|(i, p)| {
                let lot = lc_land::Lot {
                    node: p.node,
                    street: p.street,
                    front: p.front,
                    depth_m: p.depth_m,
                };
                let built = self.land.occupant[i].map_or(0.0, |b| {
                    self.land.built_depth(&self.land.buildings[b as usize])
                });
                let open = self.land.occupant[i].is_none();
                (lot, built, open)
            })
            .collect();
        let near =
            |q: &lc_land::ground::Quad| zone.as_ref().is_none_or(|z| !z.overlapping(q).is_empty());
        // Streets near a change are laid out afresh, each side whole, so
        // its lots keep an even width from corner to corner.
        // That is every side near a change, and every side with a lot
        // that reaches near one.
        let pair = |a: NodeId, b: NodeId| [a.min(b), a.max(b)];
        let mut relaid: std::collections::BTreeSet<[NodeId; 2]> = old
            .iter()
            .filter(|(lot, _, _)| near(&lot.corners()))
            .map(|(lot, _, _)| pair(lot.street[0], lot.street[1]))
            .collect();
        let lay_side: Vec<bool> = sides
            .iter()
            .map(|s| {
                relaid.contains(&pair(s.a, s.b))
                    || near(&lc_land::ground::band(
                        pos[s.a as usize],
                        pos[s.b as usize],
                        s.setback_m,
                    ))
            })
            .collect();
        relaid.extend(
            sides
                .iter()
                .zip(&lay_side)
                .filter(|(_, &l)| l)
                .map(|(s, _)| pair(s.a, s.b)),
        );
        let on_relaid = |lot: &lc_land::Lot| relaid.contains(&pair(lot.street[0], lot.street[1]));
        // Lots away from every change stay as they are.
        let (stay, released): (Vec<_>, Vec<_>) = old
            .into_iter()
            .partition(|(lot, _, _)| zone.is_some() && !near(&lot.corners()) && !on_relaid(lot));
        // Empty lots that stay may reach deeper if the edit closed the
        // block behind them; lots with anything on them keep their shape.
        // Only a change within sight behind a lot can do that.
        let open: Vec<bool> = stay
            .iter()
            .map(|(lot, _, open)| {
                *open
                    && near(
                        &lc_land::Lot {
                            depth_m: lc_land::lots::OPEN_COUNTRY_M,
                            ..*lot
                        }
                        .corners(),
                    )
            })
            .collect();
        let mut kept: Vec<lc_land::Lot> = stay.into_iter().map(|(lot, _, _)| lot).collect();
        // Near a change, built lots stay unless a street now runs through
        // the building.
        let built: Vec<(lc_land::Lot, f32)> = released
            .into_iter()
            .filter(|(_, b, _)| *b > 0.0)
            .map(|(lot, b, _)| (lot, b))
            .collect();
        kept.extend(
            lc_land::lots::standing_lots(pos, &sides, &built)
                .into_iter()
                .flatten(),
        );
        let lay = |i: usize| lay_side[i];
        let may_deepen = |k: usize| open.get(k).copied().unwrap_or(false);
        let fresh =
            lc_land::lots::frontage_lots_where(pos, &sides, params, &lay, &mut kept, &may_deepen);
        let mut lots = kept.clone();
        lots.extend(lc_land::lots::clear_of(fresh, &kept));
        // Nothing is built on the ground a station stands on.
        let stations = self.sited_station_footprints();
        lots.retain(|lot| {
            !stations
                .iter()
                .any(|f| station_site::quads_overlap(&lot.corners(), f))
        });
        // Nothing is built in the water (as far as the water reaches on
        // the terrain grid, a few metres past the shore as drawn) or on
        // slopes too steep to build, as the ground is graded to the
        // streets.
        let mut grades = Vec::new();
        self.graded_ground();
        if let (Some((_, g)), Some(t)) = (&self.graded, &self.terrain) {
            lots.retain(|lot| {
                let c = lot.corners();
                let mid = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                let probes = [
                    c[0],
                    c[1],
                    c[2],
                    c[3],
                    mid(c[0], c[2]),
                    mid(c[0], c[1]),
                    mid(c[2], c[3]),
                ];
                !probes.iter().any(|&p| t.is_water(p)) && g.grade_across(&c) <= MAX_BUILD_GRADE
            });
            grades = lots
                .iter()
                .map(|lot| g.grade_across(&lot.corners()))
                .collect();
        }
        let demolished = self.land.relayout(&lots);
        // Park on open ground under a new street or station goes; the
        // rest counts at the corner now nearest it.
        self.fit_open_parks();
        for (p, g) in self.land.parcels.iter_mut().zip(grades) {
            p.grade = g;
        }
        // A pedestrian street still takes deliveries in the morning; an
        // alley is too narrow for any van.
        let g = &self.network;
        for p in &mut self.land.parcels {
            let [a, b] = p.street;
            p.vehicle_access = !g
                .out_edges(a)
                .iter()
                .any(|e| e.to == b && StreetKind::of_edge(e) == StreetKind::Alley);
        }
        demolished
    }

    /// The ground the city stands on, graded to its streets (cuttings,
    /// embankments, level junctions; see [`lc_network::graded`]): what
    /// lots are checked against and what a viewer draws. Made from the
    /// terrain once, then graded again only near streets that changed.
    /// `None` on flat land.
    pub fn graded_ground(&mut self) -> Option<&GradedGround> {
        let t = self.terrain.as_ref()?;
        let key = terrain_key(t);
        if self.graded.as_ref().is_none_or(|(k, _)| *k != key) {
            self.graded = Some((key, GradedGround::new(t)));
        }
        let g = &self.network;
        let mut streets = Vec::new();
        for a in 0..g.node_count() as u32 {
            for e in g.out_edges(a) {
                if a < e.to {
                    streets.push(lc_network::graded::GradedStreet {
                        a,
                        b: e.to,
                        half_m: lc_network::graded::street_half_m(StreetKind::of_edge(e)),
                    });
                }
            }
        }
        let (_, ground) = self.graded.as_mut()?;
        ground.grade(&streets, g.positions(), &self.node_heights);
        Some(ground)
    }

    /// [`City::graded_ground`] as the lots were last laid out on it (after
    /// every edit), without grading again.
    pub fn graded(&self) -> Option<&GradedGround> {
        self.graded.as_ref().map(|(_, g)| g)
    }

    /// Puts the city on `terrain` (or flat land): node heights, the slope
    /// of every street, bridges and which lots can be built change, and
    /// lots are laid out again.
    pub fn set_terrain(&mut self, terrain: Option<Terrain>) {
        self.terrain = terrain;
        if let Some(map) = &self.street_map {
            self.network = map.to_graph();
        }
        self.apply_heights();
        // Water and slopes change everywhere: every lot is laid out again.
        self.laid_out = None;
        self.lay_out_lots();
        self.car_weights.clear();
        self.foot_volume.clear();
        self.last_day = None;
        self.last_drive = None;
        self.last_foot = None;
    }

    /// Sets node heights from the terrain and the slope of every edge
    /// from them. Call after the network is rebuilt.
    fn apply_heights(&mut self) {
        let Some(t) = &self.terrain else {
            self.node_heights.clear();
            return;
        };
        let pos = self.network.positions();
        let mut h: Vec<f32> = pos.iter().map(|&p| t.street_level_at(p)).collect();
        // Bridge approaches: a deck stands well above its banks, so the
        // street climbs to it on an embankment no steeper than
        // MAX_RAMP_GRADE. Starting from the nodes over water, lower ends of
        // steep edges are raised until every approach is gentle.
        let mut ramp: Vec<bool> = pos.iter().map(|&p| t.is_water(p)).collect();
        for _ in 0..64 {
            let mut changed = false;
            for u in 0..self.network.node_count() {
                for e in self.network.out_edges(u as u32) {
                    let v = e.to as usize;
                    if !(ramp[u] || ramp[v]) {
                        continue;
                    }
                    let limit = MAX_RAMP_GRADE * e.length_m.max(1) as f32;
                    let (lo, hi) = if h[u] < h[v] { (u, v) } else { (v, u) };
                    if h[hi] - h[lo] > limit + 1e-3 {
                        h[lo] = h[hi] - limit;
                        ramp[lo] = true;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        self.node_heights = h;
        let g = std::mem::take(&mut self.network);
        self.network = g.with_grades(&self.node_heights);
    }

    /// Is the street from node `a` to node `b` a bridge: does it cross
    /// water anywhere along its length?
    pub fn is_bridge(&self, a: u32, b: u32) -> bool {
        let Some(t) = &self.terrain else {
            return false;
        };
        let pos = self.network.positions();
        let (p, q) = (pos[a as usize], pos[b as usize]);
        let len = (q[0] - p[0]).hypot(q[1] - p[1]);
        let steps = (len / 5.0).ceil().max(1.0) as usize;
        (0..=steps).any(|k| {
            let f = k as f32 / steps as f32;
            t.is_water([p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f])
        })
    }

    /// One development round: developers consider `share` of all parcels
    /// and build where the location, demand and rules make it pay.
    pub fn develop(&mut self, share: f64) -> RoundReport {
        self.apply_policies();
        let loc = self.location();
        self.develop_at(&loc, share)
    }

    /// A developer's sums for lot `parcel` today, for the lot inspector:
    /// rents, costs and the margin behind what stands there or why it is
    /// empty (see [`lc_land::develop::Appraisal`]). Reads today's policies
    /// and demand, and changes nothing the simulation keeps.
    pub fn appraise_lot(&mut self, parcel: usize) -> Option<lc_land::develop::Appraisal> {
        if parcel >= self.land.parcels.len() {
            return None;
        }
        self.apply_policies();
        let loc = self.location();
        let market = self.market_today();
        Some(lc_land::develop::appraise(
            &self.land,
            &loc,
            &self.build_rules,
            &market,
            parcel,
            self.day() as u32,
        ))
    }

    /// One development round with location quality already measured.
    fn develop_at(&mut self, loc: &Location, share: f64) -> RoundReport {
        self.market = self.market_today();
        let seed = self.seed ^ 0xDE5E_1095 ^ self.day().wrapping_mul(0x2545_F491_4F6C_DD1D);
        let day = self.day() as u32;
        let report = lc_land::develop(
            &mut self.land,
            loc,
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

    /// Rewrites streets in place. `change(from, to, edge)` returns the new
    /// `(speed m/s, modes)` for an edge, or `None` to keep it. Edge order and
    /// node positions are kept, so per-edge data stays valid; changed edges
    /// forget what drivers learned about them.
    pub fn rebuild_streets(
        &mut self,
        change: impl Fn(u32, u32, &lc_network::Edge) -> Option<(f32, Modes)>,
    ) -> usize {
        let g = &self.network;
        let mut specs = Vec::with_capacity(g.edge_count());
        let mut changed = Vec::new();
        for u in 0..g.node_count() as u32 {
            for i in g.edge_range(u) {
                let e = g.edge(i);
                let old_speed = e.length_m as f32 / (e.car_ms.max(1) as f32 / 1000.0);
                let (speed_mps, modes) = match change(u, e.to, e) {
                    Some(new) => {
                        changed.push(i);
                        new
                    }
                    None => (old_speed, e.modes),
                };
                specs.push(EdgeSpec {
                    from: u,
                    to: e.to,
                    length_m: e.length_m as f32,
                    speed_mps,
                    modes,
                });
            }
        }
        let mut network = Graph::from_edges(g.node_count(), &specs);
        if !g.positions().is_empty() {
            network = network.with_positions(g.positions().to_vec());
        }
        self.network = network;
        self.apply_heights();
        if self.car_weights.len() == self.network.edge_count() {
            for &i in &changed {
                self.car_weights[i] = self.network.edge(i).car_ms;
            }
        }
        changed.len()
    }

    /// Sets the street between nodes `a` and `b` (both directions) to
    /// `kind`. Returns false if no street joins them.
    pub fn set_street(&mut self, a: u32, b: u32, kind: StreetKind) -> bool {
        if self.street_map.is_some() {
            return self.edit_map(|m| m.set_kind(a, b, kind));
        }
        let n = self.rebuild_streets(|u, v, _| {
            ((u, v) == (a, b) || (u, v) == (b, a)).then(|| (kind.speed_mps(), kind.modes()))
        });
        n > 0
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

    /// Blends a day's walkers per edge into [`City::foot_volume`]: half
    /// the new day, half what came before, so passing trade (and the rents
    /// it brings) settles rather than jumping with each day's trips.
    fn learn_foot_volume(&mut self, walked: &[u32]) {
        if self.foot_volume.len() == walked.len() {
            for (v, &w) in self.foot_volume.iter_mut().zip(walked) {
                *v = 0.5 * *v + 0.5 * w as f32;
            }
        } else {
            self.foot_volume = walked.iter().map(|&w| w as f32).collect();
        }
    }

    /// People walking past each parcel's front in a day, both ways along
    /// the street it faces; zeros before anyone has walked.
    pub fn passers(&self) -> Vec<f32> {
        let g = &self.network;
        let vol = &self.foot_volume;
        if vol.len() != g.edge_count() {
            return vec![0.0; self.land.parcels.len()];
        }
        let along = |a: u32, b: u32| {
            g.find_edge(a, b, Profile::Walk, None)
                .map_or(0.0, |e| vol[e])
        };
        self.land
            .parcels
            .iter()
            .map(|p| {
                let [a, b] = p.street;
                if a == b {
                    0.0
                } else {
                    along(a, b) + along(b, a)
                }
            })
            .collect()
    }

    /// Plans trips and returns each car trip's route as edge indices,
    /// paired with the trip's index in `self.trips`.
    pub fn plan_and_route(&mut self) -> Vec<(usize, CarJourney)> {
        self.apply_policies();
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
        let gates = self.gateways();
        let net = Network {
            walk: &statics.walk,
            bike: &statics.bike,
            car: &car,
            timetable: &self.timetable,
            access: &statics.access,
            away: &gates,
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
        self.trips.extend(self.incommuter_trips(&mut q, day_seed));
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
        let walked = foot::walk_volume(&self.network, &statics.walk, &self.trips);
        self.learn_foot_volume(&walked);
        self.last_foot = self.record_drives.then(|| {
            foot::RecordedFoot::record(
                &self.network,
                &statics.walk,
                &statics.bike,
                &self.trips,
                &self.signals(),
            )
        });
        self.static_routers = Some(statics);
        journeys
    }

    /// Works today's trips and traffic out again to show them, without
    /// learning from them: what households plan next, what drivers expect
    /// and the day's numbers stay as they were, so the days after go
    /// exactly as they would have. For a city just loaded from a save,
    /// which keeps none of that. Does nothing (and returns false) unless
    /// today's traffic day has run.
    pub fn replay_today(&mut self) -> bool {
        if self.last_day.as_ref().is_none_or(|s| s.day != self.day()) {
            return false;
        }
        let plans = self.population.p_plan.clone();
        let (choice, rules) = (self.choice.clone(), self.build_rules.clone());
        let walked = self.foot_volume.clone();
        let journeys = self.plan_and_route();
        self.foot_volume = walked;
        self.population.p_plan = plans;
        self.choice = choice;
        self.build_rules = rules;
        if self.record_drives {
            let links = self.links();
            let list: Vec<CarJourney> = journeys.into_iter().map(|j| j.1).collect();
            let mut result = lc_movement::simulate_day_traced(&links, &list, true);
            self.last_drive = result.trace.take().map(|trace| RecordedDrive {
                journeys: list,
                trace,
                links,
            });
        }
        true
    }

    /// One calendar day of a running city: the clock moves to the next
    /// midnight, everyone who lives here travels through the day, and the
    /// city grows hour by hour as they do (see [`City::grow_day`]):
    /// households that move in today travel from tomorrow. Advances the
    /// clock by exactly one day, unlike calling [`City::grow_day`] and
    /// [`City::run_traffic_day`] separately, which each count a day.
    pub fn live_day(&mut self, develop_share: f64) -> DayStats {
        self.now = (self.day() + 1) * MS_PER_DAY;
        // Trips go to what stands this morning, edits since yesterday's
        // growth included (a new park, a cleared lot).
        self.refresh_opportunities();
        let stats = self.rerun_today();
        self.grow_through_today(develop_share);
        stats
    }

    /// Plans and drives today's traffic again without moving the clock,
    /// e.g. after the player changed the streets mid-day.
    pub fn rerun_today(&mut self) -> DayStats {
        let today = self.now;
        let stats = self.run_traffic_day().clone();
        self.now = today;
        stats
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
        let links = self.links();
        let list: Vec<CarJourney> = journeys.iter().map(|j| j.1.clone()).collect();
        let mut result = lc_movement::simulate_day_traced(&links, &list, self.record_drives);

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
        let quiet: f64 = list
            .iter()
            .map(|j| {
                let last = j.links.len().saturating_sub(1);
                j.links
                    .iter()
                    .enumerate()
                    .map(|(i, &l)| links.quiet_ms(l as usize, i == last) as f64)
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

        self.last_drive = result.trace.take().map(|trace| RecordedDrive {
            journeys: list.clone(),
            trace,
            links: links.clone(),
        });
        self.last_day = Some(DayStats {
            day: self.day(),
            car_trips: list.len(),
            mean_car_minutes: actual,
            mean_free_flow_minutes: free,
            mean_quiet_minutes: quiet,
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

/// What lots were last laid out round: every street side with its ends'
/// positions, and every station's ground (see [`City::laid_out`]).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LaidOut {
    /// Sorted, so two layouts compare side by side.
    pub sides: Vec<LaidSide>,
    pub stations: Vec<[[f32; 2]; 4]>,
}

/// One street side as lots were laid out along it.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize)]
pub struct LaidSide {
    pub a: NodeId,
    pub b: NodeId,
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub setback_m: f32,
    pub frontage: bool,
    pub lot_frontage_m: Option<f32>,
}

impl LaidOut {
    fn of(
        pos: &[[f32; 2]],
        sides: &[lc_land::StreetSide],
        stations: Vec<[[f32; 2]; 4]>,
    ) -> LaidOut {
        let mut sides: Vec<LaidSide> = sides
            .iter()
            .map(|s| LaidSide {
                a: s.a,
                b: s.b,
                from: pos[s.a as usize],
                to: pos[s.b as usize],
                setback_m: s.setback_m,
                frontage: s.frontage,
                lot_frontage_m: s.lot_frontage_m,
            })
            .collect();
        sides.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        LaidOut { sides, stations }
    }

    /// The ground near whatever differs between `self` and `now`: every
    /// side or station in one but not the other, widened by as far as a
    /// lot and its yard reach, since lots there are cut round it.
    fn changes(&self, now: &LaidOut, params: &lc_land::LotParams) -> lc_land::Ground {
        use lc_land::ground::{band, Claim, Holder};
        let reach = params.max_depth_m + params.courtyard_m;
        let mut zone = lc_land::Ground::new();
        let mut mark = |q| zone.add(q, Holder::Street(0), Claim::Street);
        for (mine, theirs) in [(&self.sides, &now.sides), (&now.sides, &self.sides)] {
            for s in mine.iter().filter(|s| !theirs.contains(s)) {
                // Past its ends too: lots fan out round a dead end, and
                // a street's corner lots reach round onto the next.
                let w = s.setback_m + reach;
                let (dx, dy) = (s.to[0] - s.from[0], s.to[1] - s.from[1]);
                let l = dx.hypot(dy).max(1e-6);
                let (ux, uy) = (dx / l * w, dy / l * w);
                mark(band(
                    [s.from[0] - ux, s.from[1] - uy],
                    [s.to[0] + ux, s.to[1] + uy],
                    w,
                ));
            }
        }
        for (mine, theirs) in [
            (&self.stations, &now.stations),
            (&now.stations, &self.stations),
        ] {
            for f in mine.iter().filter(|f| !theirs.contains(f)) {
                // The footprint widened by `reach` along both its sides.
                let unit = |p: [f32; 2], q: [f32; 2]| {
                    let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                    let l = dx.hypot(dy).max(1e-6);
                    [dx / l * reach, dy / l * reach]
                };
                let (u, v) = (unit(f[0], f[1]), unit(f[1], f[2]));
                let at = |p: [f32; 2], su: f32, sv: f32| {
                    [p[0] + u[0] * su + v[0] * sv, p[1] + u[1] * su + v[1] * sv]
                };
                mark([
                    at(f[0], -1.0, -1.0),
                    at(f[1], 1.0, -1.0),
                    at(f[2], 1.0, 1.0),
                    at(f[3], -1.0, 1.0),
                ]);
            }
        }
        zone
    }
}

/// A fingerprint of a terrain: its grid, heights and water.
fn terrain_key(t: &Terrain) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |x: u32| {
        h ^= x as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for v in [t.origin[0], t.origin[1], t.cell_m] {
        eat(v.to_bits());
    }
    eat(t.nx as u32);
    eat(t.ny as u32);
    for v in t.ground.iter().chain(&t.water) {
        eat(v.to_bits());
    }
    h
}

/// Every street once (from the lower node id), with its setback and
/// whether buildings may face it, for laying out lots.
pub fn street_sides(g: &Graph) -> Vec<lc_land::StreetSide> {
    let mut out = Vec::new();
    for a in 0..g.node_count() as u32 {
        for e in g.out_edges(a) {
            let kind = StreetKind::of_edge(e);
            if a < e.to && kind != StreetKind::Removed {
                out.push(lc_land::StreetSide {
                    a,
                    b: e.to,
                    setback_m: kind.setback_m(),
                    frontage: kind.has_frontage(),
                    lot_frontage_m: kind.lot_frontage_m(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod wealth_tests {
    use super::*;

    #[test]
    fn area_wealth_follows_the_incomes_of_neighbours() {
        let mut city = scenario::sandbox_town(3);
        for _ in 0..5 {
            city.grow_day(0.2);
        }
        // Households get richer from west to east.
        let pos = city.network.positions().to_vec();
        let pop = &mut city.population;
        for h in 0..pop.household_count() {
            pop.hh_income[h] = 20_000.0 + 50.0 * pos[pop.hh_home[h] as usize][0];
        }
        let wealth = city.area_wealth();
        assert_eq!(wealth.len(), city.land.parcels.len());
        assert!(wealth.iter().all(|w| (0.0..=1.0).contains(w)));
        let x = |p: &lc_land::Parcel| (p.front[0][0] + p.front[1][0]) / 2.0;
        // Lots with people living near them (the rest are 0.5).
        let lived: Vec<(&lc_land::Parcel, f32)> = city
            .land
            .parcels
            .iter()
            .zip(wealth.iter().copied())
            .filter(|&(_, w)| w != 0.5)
            .collect();
        assert!(lived.len() > 100);
        let mut xs: Vec<f32> = lived.iter().map(|(p, _)| x(p)).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        let mid = xs[xs.len() / 2];
        let mean = |east: bool| {
            let v: Vec<f32> = lived
                .iter()
                .filter(|(p, _)| (x(p) > mid) == east)
                .map(|&(_, w)| w)
                .collect();
            v.iter().sum::<f32>() / v.len() as f32
        };
        let (west, east) = (mean(false), mean(true));
        assert!(east > west + 0.3, "west {west}, east {east}");
        assert_eq!(wealth, city.area_wealth(), "deterministic");
    }
}

#[cfg(test)]
mod street_tests {
    #[test]
    fn a_live_day_is_one_day() {
        let mut a = scenario::sandbox_town(3);
        let mut b = scenario::sandbox_town(3);
        for _ in 0..3 {
            let day = a.day();
            let sa = a.live_day(0.1);
            let sb = b.live_day(0.1);
            assert_eq!(a.day(), day + 1);
            assert_eq!(sa.car_trips, sb.car_trips);
        }
        assert!(a.population.household_count() > 0);
        assert_eq!(
            a.population.household_count(),
            b.population.household_count()
        );
    }

    use super::*;

    #[test]
    fn set_street_changes_one_street_and_keeps_the_rest() {
        let mut city = scenario::sandbox_town(1);
        let (a, b) = (10 * 40 + 20, 11 * 40 + 20); // on the x = 20 avenue
        let before: Vec<_> = city.network.edges().to_vec();
        let positions = city.network.positions().to_vec();
        city.car_weights = city.network.edges().iter().map(|e| e.car_ms + 7).collect();

        assert!(city.set_street(a, b, StreetKind::CarFree));
        let g = &city.network;
        assert_eq!(g.positions(), positions.as_slice());
        assert_eq!(g.edge_count(), before.len());
        assert!(g.find_edge(a, b, Profile::Car, None).is_none());
        assert!(g.find_edge(b, a, Profile::Car, None).is_none());
        let walk = g.find_edge(a, b, Profile::Walk, None).unwrap();
        let changed: Vec<usize> = (0..before.len())
            .filter(|&i| g.edge(i) != &before[i])
            .collect();
        assert_eq!(changed.len(), 2, "only the two directions change");
        assert!(changed.contains(&walk));
        // Learned times survive everywhere else; the changed street resets.
        for (i, old) in before.iter().enumerate() {
            let expect = if changed.contains(&i) {
                g.edge(i).car_ms
            } else {
                old.car_ms + 7
            };
            assert_eq!(city.car_weights[i], expect);
        }

        assert!(city.set_street(a, b, StreetKind::Avenue));
        assert_eq!(
            city.network.edges(),
            before.as_slice(),
            "back to the original avenue"
        );
        assert!(
            !city.set_street(0, 1599, StreetKind::Local),
            "no street joins far corners"
        );
    }
}

#[cfg(test)]
mod local_layout_tests {
    use super::*;
    use lc_land::ground::{band, quads_overlap};
    use lc_network::rng::Rng;

    fn lots_of(city: &City) -> Vec<lc_land::Lot> {
        city.land
            .parcels
            .iter()
            .filter(|p| p.depth_m > 0.0)
            .map(|p| lc_land::Lot {
                node: p.node,
                street: p.street,
                front: p.front,
                depth_m: p.depth_m,
            })
            .collect()
    }

    /// No two lots overlap and no lot reaches into a street.
    fn assert_clean(city: &City, label: &str) {
        let lots = lots_of(city);
        let pos = city.network.positions();
        let sides = street_sides(&city.network);
        for (i, a) in lots.iter().enumerate() {
            let ra = a.corners();
            for b in &lots[i + 1..] {
                assert!(
                    !quads_overlap(&ra, &b.corners()),
                    "{label}: lots overlap {a:?} {b:?}"
                );
            }
            for s in &sides {
                let street = band(pos[s.a as usize], pos[s.b as usize], s.setback_m - 0.3);
                assert!(
                    !quads_overlap(&ra, &street),
                    "{label}: lot {a:?} in street {s:?}"
                );
            }
        }
    }

    fn area(city: &City) -> f32 {
        lots_of(city)
            .iter()
            .map(|l| {
                l.depth_m * {
                    let [p, q] = l.front;
                    (q[0] - p[0]).hypot(q[1] - p[1])
                }
            })
            .sum()
    }

    fn cover(city: &City) -> f32 {
        lc_land::frontage_cover(
            city.network.positions(),
            &street_sides(&city.network),
            &lots_of(city),
        )
    }

    #[test]
    fn local_layouts_stay_clean_and_cover_like_a_full_one() {
        // Oracle: after every edit of a random drawn map, laying out only
        // the land near the edit gives lots as clean as laying out the
        // whole map afresh, covering nearly as much of the frontage.
        for seed in 0..12 {
            let mut rng = Rng::new(seed);
            let mut city = City::blank(seed, 0);
            let r = |rng: &mut Rng| [rng.below(700) as f32, rng.below(700) as f32];
            for step in 0..10 {
                let kind = [
                    StreetKind::Local,
                    StreetKind::Avenue,
                    StreetKind::Alley,
                    StreetKind::CarFree,
                ][rng.below(4) as usize];
                let (a, b) = (r(&mut rng), r(&mut rng));
                city.draw_street(a, b, kind);
                assert_clean(&city, &format!("seed {seed} step {step}"));
            }
            let local = cover(&city);
            let mut full = City::blank(seed, 0);
            full.street_map = city.street_map.clone();
            full.rebuild_network();
            let whole = cover(&full);
            assert!(
                local >= whole - 0.01,
                "seed {seed}: local layouts cover {local:.3} of the frontage, a full one {whole:.3}"
            );
            // Lots reach as deep: a block closed by a later street
            // deepens the empty lots already round it.
            let (local, whole) = (area(&city), area(&full));
            assert!(
                local >= 0.98 * whole,
                "seed {seed}: local layouts make {local:.0} m² of lots, a full one {whole:.0} m²"
            );
        }
    }

    #[test]
    fn an_edit_leaves_lots_away_from_it_exactly_as_they_were() {
        // A drawn grid of 200 m blocks, 1.4 km square.
        let mut city = City::blank(5, 0);
        for k in 0..8 {
            let v = k as f32 * 200.0;
            city.draw_street([0.0, v], [1400.0, v], StreetKind::Local);
            city.draw_street([v, 0.0], [v, 1400.0], StreetKind::Local);
        }
        let before = lots_of(&city);
        // A short street across one block, near (1100, 1100).
        city.draw_street([1000.0, 1100.0], [1200.0, 1100.0], StreetKind::Local);
        let after = lots_of(&city);
        let near = |l: &lc_land::Lot| {
            let [p, _] = l.front;
            (p[0] - 1100.0).hypot(p[1] - 1100.0) < 300.0
        };
        let far_before: Vec<_> = before.iter().filter(|l| !near(l)).collect();
        let far_after: Vec<_> = after.iter().filter(|l| !near(l)).collect();
        assert!(far_before.len() > 1_000);
        assert_eq!(far_before, far_after);
        // And near it the land was cut afresh.
        let near_before: Vec<_> = before.iter().filter(|l| near(l)).collect();
        let near_after: Vec<_> = after.iter().filter(|l| near(l)).collect();
        assert_ne!(near_before, near_after);
    }
}
