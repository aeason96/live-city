//! Land value, rents and developer decisions. No zoning anywhere.
//!
//! Each round, developers look at a random sample of parcels. For each
//! one they price every project type they know (from a one-storey workshop
//! to a ten-storey office over shops) at every height the rules allow, and
//! build the most profitable one if it clears their required margin.
//!
//! Rents per use come from location (accessibility) and from scarcity
//! (demand versus supply of that use citywide). Mixed use is not a rule but
//! an outcome: on a busy walkable street, ground-floor shops out-earn flats.

use crate::parcels::{Building, Land, Use, LARGE_HOME_M2};
use lc_network::rng::Rng;

/// The limits policies place on what developers may build.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct BuildRules {
    /// Height limit in floors.
    pub max_floors: u8,
    /// Floor area ratio cap: total floor area / parcel area.
    pub max_far: f32,
    /// Largest share of the parcel the footprint may cover.
    pub max_lot_coverage: f32,
    /// Parking spaces required per home.
    pub parking_per_home: f32,
    /// Parking spaces required per 100 m² of shops, offices or workshops.
    pub parking_per_100m2_commercial: f32,
}

impl Default for BuildRules {
    fn default() -> Self {
        BuildRules {
            max_floors: 8,
            max_far: 6.0,
            max_lot_coverage: 0.7,
            parking_per_home: 0.0,
            parking_per_100m2_commercial: 0.0,
        }
    }
}

/// Market conditions developers respond to.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Market {
    /// Floor area people and firms want, per use (m²), citywide.
    pub demand_m2: [f32; 5],
    /// How strongly rents respond to scarcity.
    pub scarcity_elasticity: f32,
    /// Construction cost per m² of a walk-up building (see
    /// [`Market::walkup_floors`]).
    pub build_cost_m2: f32,
    /// What each storey above walk-up height adds to the cost of every m²
    /// of the building: deeper foundations, heavier frame, more lifts.
    pub build_cost_per_floor_m2: f32,
    /// Cost of one structured parking space; a surface space is free but
    /// uses 25 m² of land.
    pub structured_parking_cost: f32,
    /// Yearly net operating income is divided by this to value a building.
    pub cap_rate: f32,
    /// Profit over cost a developer requires before building.
    pub required_margin: f32,
    /// Yearly tax on building value (policy). Land tax is deliberately not
    /// here: it is owed whether or not anything is built, so it does not
    /// change which project pays best.
    pub building_tax_rate: f32,
    /// Extra cost, as a share of construction cost, of building where
    /// neither neighbouring lot on the street is built: new service
    /// connections, no shared walls, and the risk of being first.
    pub pioneer_cost_share: f32,
    /// Extra cost, as a share of construction cost, per unit of ground
    /// grade under the lot (rise over run): excavation, retaining walls and
    /// stepped foundations. 1.0 makes a 10% slope cost 10% more.
    pub slope_cost_per_grade: f32,
    /// What passing trade adds to a shop's yearly rent per m², for each
    /// doubling of the people walking past its door (counted from
    /// [`REF_PASSERS`]): shopkeepers pay for a busy pavement, so busy
    /// streets and alleys fill with shops, bars and eateries.
    #[serde(default = "default_rent_per_passer_doubling")]
    pub rent_per_passer_doubling: f32,
    /// How much the margin developers require differs from lot to lot
    /// (the standard deviation around [`Market::required_margin`]): owners
    /// and builders differ, so a lot near the margin is built on some
    /// lots and not others, and a small change in costs or rents tips a
    /// few lots instead of all of them. Fixed per lot, so a lot does not
    /// get a new chance every day.
    #[serde(default = "default_margin_spread")]
    pub margin_spread: f32,
    /// The tallest building put up with stairs and a light frame: timber
    /// or masonry walk-ups cost the same per m² at one storey or at this
    /// many, so where flats pay a developer builds up to it.
    #[serde(default = "default_walkup_floors")]
    pub walkup_floors: u8,
    /// Extra cost, as a share of the walk-up cost per m², of going any
    /// higher: lifts, a concrete or steel frame, sprinklers and stair
    /// pressurisation. Height comes in steps, so a city has three- and
    /// four-storey streets and towers only where rents pay for the step.
    #[serde(default = "default_high_rise_cost_share")]
    pub high_rise_cost_share: f32,
    /// How far rents per use have climbed above (or fallen toward) what
    /// today's demand and supply alone would set: landlords raise rents
    /// a little every day that their space stays full with people still
    /// queueing for it, and ease them while it stands empty. A town out
    /// of land keeps getting dearer until rebuilding taller pays.
    #[serde(default = "default_rent_level")]
    pub rent_level: [f32; 5],
    /// Rent per m² of a large home (see [`LARGE_HOME_M2`]) as a multiple
    /// of the ordinary housing rent on the same lot, worked out by
    /// [`develop`] from [`Market::large_home_demand`] and the large homes
    /// standing (see [`Stock::large_home_rent`]). 0 where nobody wants
    /// one, so none are built.
    #[serde(default)]
    pub large_home_rent: f32,
    /// Large homes wanted: households who can pay for space (see
    /// `lc_sim::RICH_INCOME`). Ordinary housing demand in
    /// [`Market::demand_m2`] leaves out those who have one.
    #[serde(default)]
    pub large_home_demand: f32,
    /// Share of ordinary housing demand (see [`Market::demand_m2`]) from
    /// households who want a house of their own rather than a flat:
    /// families with children who drive. Houses are then short or
    /// plentiful on their own (see [`Stock::house_rent`]), so a town with
    /// families builds them even where flats would pay. 0 leaves housing
    /// as one market.
    #[serde(default)]
    pub house_demand_share: f32,
    /// Rent of a house (a detached ordinary home) as a multiple of the
    /// housing rent the whole housing market would set, from houses
    /// wanted and standing (see [`Stock::house_rent`]).
    #[serde(default = "one")]
    pub house_rent: f32,
    /// Rent of a flat as a multiple of the housing rent the whole housing
    /// market would set, from flats wanted and standing (see
    /// [`Stock::flat_rent`]).
    #[serde(default = "one")]
    pub flat_rent: f32,
}

fn one() -> f32 {
    1.0
}

fn default_rent_level() -> [f32; 5] {
    [1.0; 5]
}

fn default_walkup_floors() -> u8 {
    4
}

fn default_high_rise_cost_share() -> f32 {
    0.12
}

impl Market {
    /// Construction cost per m² of a building `floors` storeys high,
    /// before the use's own cost factor.
    pub fn cost_m2(&self, floors: u8) -> f32 {
        let above = floors.saturating_sub(self.walkup_floors);
        if above == 0 {
            self.build_cost_m2
        } else {
            self.build_cost_m2 * (1.0 + self.high_rise_cost_share)
                + self.build_cost_per_floor_m2 * above as f32
        }
    }
}

fn default_margin_spread() -> f32 {
    0.04
}

/// The margin the developers of parcel `p` require: the market's, shifted
/// by the lot's own fixed draw (see [`Market::margin_spread`]).
pub fn required_margin_at(market: &Market, p: usize) -> f32 {
    let mut rng = Rng::new((p as u64 + 1).wrapping_mul(0xD1B5_4A32_D192_ED03) ^ 0x6D61_7267_696E);
    let u = rng.unit_f64().max(1e-12);
    let v = rng.unit_f64();
    let z = ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()) as f32;
    market.required_margin + market.margin_spread * z.clamp(-2.5, 2.5)
}

/// People walking past a door in a day that count as one doubling of
/// passing trade in [`Market::rent_per_passer_doubling`].
pub const REF_PASSERS: f32 = 100.0;

fn default_rent_per_passer_doubling() -> f32 {
    100.0
}

/// Passing trade at a door `passers` people walk past a day: 0 for none,
/// 1 at [`REF_PASSERS`], and one more for each doubling after.
pub fn passing_trade(passers: f32) -> f32 {
    (1.0 + passers.max(0.0) / REF_PASSERS).log2()
}

impl Default for Market {
    fn default() -> Self {
        Market {
            demand_m2: [0.0; 5],
            scarcity_elasticity: 2.0,
            build_cost_m2: 1_800.0,
            build_cost_per_floor_m2: 60.0,
            structured_parking_cost: 30_000.0,
            cap_rate: 0.05,
            required_margin: 0.17,
            building_tax_rate: 0.0,
            pioneer_cost_share: 0.05,
            slope_cost_per_grade: 1.0,
            rent_per_passer_doubling: default_rent_per_passer_doubling(),
            margin_spread: default_margin_spread(),
            walkup_floors: default_walkup_floors(),
            high_rise_cost_share: default_high_rise_cost_share(),
            rent_level: default_rent_level(),
            large_home_rent: 0.0,
            large_home_demand: 0.0,
            house_demand_share: 0.0,
            house_rent: 1.0,
            flat_rent: 1.0,
        }
    }
}

/// Location quality inputs per node, each an absolute score: 0 is nothing
/// within reach, 1 is a fixed reference amount (see `lc_sim::access`), and
/// each doubling of what is reachable adds roughly the same.
#[derive(Clone, Debug, Default)]
pub struct Location {
    /// Jobs reachable without a car: on foot and by transit.
    pub transit_jobs: Vec<f32>,
    /// Jobs reachable by car, door to door.
    pub car_jobs: Vec<f32>,
    /// People reachable on foot: customers for shops.
    pub walk_people: Vec<f32>,
    /// Shops and services reachable on foot: amenity for residents.
    pub walk_retail: Vec<f32>,
    /// Share of adults with a car to drive, 0..1.
    pub car_share: f32,
    /// Premium the least accessible land already has, by use: rents count
    /// only access above it. See [`Location::with_margin`].
    pub margin: [f32; 5],
    /// Cars per household, citywide.
    pub cars_per_household: f32,
    /// People walking past each parcel's front in a day, both ways along
    /// its street, by parcel; empty before anyone has walked.
    pub passers: Vec<f32>,
    /// Parks within a short walk, scored like the other measures (1 is a
    /// reference park right by the door, see `lc_sim::access`); empty
    /// where the city has no parks.
    pub walk_parks: Vec<f32>,
    /// Schools, libraries and clinics within a walk, scored like the
    /// other measures (see `lc_sim::access`); empty where the city has
    /// none.
    pub walk_services: Vec<f32>,
    /// Floor space of schools, libraries and clinics each household at a
    /// node can count on, m²: each building's floor shared among all the
    /// households within a walk of it, nearer ones weighing more (see
    /// `lc_sim::access::services_per_household`). Empty where the city
    /// has none.
    pub service_m2_per_household: Vec<f32>,
    /// Road traffic noise at each node, dB (see `lc_sim::noise`); empty
    /// where it has not been measured.
    pub noise_db: Vec<f32>,
}

impl Location {
    /// How much a car owner at `node` depends on the car: the share of
    /// their job access that only the car gives, 0..1. Zero where walking
    /// and transit reach as much as driving.
    pub fn car_dependence(&self, node: usize) -> f32 {
        let (t, c) = (self.transit_jobs[node], self.car_jobs[node]);
        if c <= 0.0 {
            return 0.0;
        }
        ((c - t) / c).clamp(0.0, 1.0)
    }

    /// Parking the market provides at `node` without any rule: spaces per
    /// home for residents' cars, and per 100 m² of shops, offices and
    /// workshops for workers and customers who drive. Both scale with
    /// how much people here depend on the car.
    pub fn market_parking(&self, node: usize) -> (f32, f32) {
        let d = self.car_dependence(node);
        (
            self.cars_per_household * d,
            MAX_COMMERCIAL_PARKING * self.car_share * d,
        )
    }

    /// Jobs within reach of a typical adult at `node`: those with a car
    /// use whichever is better, the rest walk and ride transit.
    pub fn household_jobs(&self, node: usize) -> f32 {
        let (t, c) = (self.transit_jobs[node], self.car_jobs[node]);
        (1.0 - self.car_share) * t + self.car_share * t.max(c)
    }
}

/// Spaces per 100 m² of commercial floor where everyone drives: about the
/// 3 to 4 per 1,000 ft² that car-oriented suburbs provide.
pub const MAX_COMMERCIAL_PARKING: f32 = 3.5;

/// What a park scoring 1 in [`Location::walk_parks`] adds to the yearly
/// rent of a m² of home nearby: about a sixth on a typical street, in
/// line with the 8 to 20% that homes facing a park fetch.
pub const PARK_RENT: f32 = 40.0;

/// What schools, libraries and clinics scoring 1 in
/// [`Location::walk_services`] add to the yearly rent of a m² of home
/// nearby: families pay for a good school within a walk.
pub const SERVICE_RENT: f32 = 30.0;

/// Traffic noise people notice in their homes from this level up, dB: a
/// quiet residential street stays below it.
pub const QUIET_DB: f32 = 60.0;

/// What each dB of traffic noise above [`QUIET_DB`] takes off the yearly
/// rent of a m² of home: about 1% of a typical rent, in line with the
/// 0.5 to 1% per dB that hedonic studies of road noise find.
pub const NOISE_RENT_PER_DB: f32 = 0.6;

/// Noise at `node` above [`QUIET_DB`], dB; 0 where unmeasured.
pub fn noise_above(loc: &Location, node: usize) -> f32 {
    loc.noise_db
        .get(node)
        .map_or(0.0, |&db| (db - QUIET_DB).max(0.0))
}

/// Rent every location earns whatever its access: what the use is worth
/// on the least accessible land the city would still build on.
pub const BASE_RENT: [f32; 5] = [100.0, 60.0, 100.0, 90.0, 0.0];

/// What access at `node` adds to yearly rent per m², by use, before the
/// city's margin is subtracted.
pub fn location_premium(loc: &Location, node: usize) -> [f32; 5] {
    let wj = loc.transit_jobs[node];
    let cj = loc.car_jobs[node];
    let wp = loc.walk_people[node];
    let wr = loc.walk_retail[node];
    // A park a short walk away is worth paying for: green outlook, a
    // place for children and dogs, quiet.
    let parks = loc.walk_parks.get(node).copied().unwrap_or(0.0);
    // So is a school, library and doctor within a walk.
    let services = loc.walk_services.get(node).copied().unwrap_or(0.0);
    let housing =
        80.0 * loc.household_jobs(node) + 60.0 * wr + PARK_RENT * parks + SERVICE_RENT * services;
    // Shops live on foot traffic.
    let retail = 300.0 * wp;
    // Offices want access to a large labour pool and to each other.
    let office = 150.0 * wj + 80.0 * cj;
    // Workshops want road access.
    let workshop = 60.0 * cj;
    [housing, retail, office, workshop, 0.0]
}

impl Location {
    /// Sets the margin to the 10th percentile of each use's premium over
    /// `nodes` (the city's lots): the access the worst land already has.
    pub fn with_margin(mut self, nodes: impl Iterator<Item = usize>) -> Location {
        self.margin = [0.0; 5];
        let premiums: Vec<[f32; 5]> = nodes.map(|n| location_premium(&self, n)).collect();
        if premiums.is_empty() {
            return self;
        }
        for u in 0..5 {
            let mut v: Vec<f32> = premiums.iter().map(|p| p[u]).collect();
            v.sort_by(|a, b| a.total_cmp(b));
            self.margin[u] = v[v.len() / 10];
        }
        self
    }
}

/// Base yearly rent per m² for each use at a location before scarcity.
///
/// Differential rent, as in the bid-rent model: a site earns the base
/// rent plus how much better its access is than the margin. Access is
/// absolute, so a network that makes everywhere about equally reachable
/// (fast roads on a small town) leaves little premium for the centre,
/// while one where reach falls off quickly (walking, trams) makes the
/// best-connected streets worth far more than the rest.
pub fn location_rent(loc: &Location, node: usize) -> [f32; 5] {
    let p = location_premium(loc, node);
    let mut rent = BASE_RENT;
    for u in 0..5 {
        rent[u] += (p[u] - loc.margin[u]).max(0.0);
    }
    // Traffic noise takes off homes' rent wherever they are, after the
    // margin: the loudest corner is still worth less than a quiet one
    // with the same access.
    let h = Use::Housing.index();
    rent[h] = (rent[h] - NOISE_RENT_PER_DB * noise_above(loc, node)).max(0.5 * BASE_RENT[h]);
    rent
}

/// A project type: which use goes on the ground floor and which above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Template {
    pub ground: Use,
    pub upper: Use,
    pub min_floors: u8,
    pub max_floors: u8,
    /// A detached house: one or two homes standing in a yard (see
    /// [`DETACHED_COVERAGE`]), built cheaply in timber frame.
    pub detached: bool,
    /// A large house: one home of up to [`LARGE_HOME_M2`] in its grounds,
    /// let at the large-home rent (see [`Market::large_home_rent`]).
    pub large: bool,
}

/// Share of its lot a detached house covers: the rest is front yard,
/// garden and driveway.
pub const DETACHED_COVERAGE: f32 = 0.3;
/// Most floor area a detached house has: two homes' worth.
pub const DETACHED_MAX_M2: f32 = 180.0;
/// Building cost of a timber-frame house relative to flats per m² (before
/// flats' extra cost per storey): no lifts, shared stairs or fire
/// separation, and light foundations; a quarter less, as builders'
/// price books have a frame house against walk-up flats. Where rents are too low for flats
/// to pay, or tenants' cars would need more parking than a lot can hold,
/// a house can still pay; where rents are high, flats earn far more from
/// the same lot. So houses fill the cheaper land at the edge of town.
pub const DETACHED_COST_FACTOR: f32 = 0.75;
/// Building cost of a large house relative to flats per m²: the same
/// light frame as a house, with costlier finishes, more bathrooms and
/// landscaped grounds.
pub const LARGE_HOME_COST_FACTOR: f32 = 1.2;
/// Rent per m² of a large home over an ordinary one on the same lot:
/// what households who can pay for space pay for a whole house in its
/// own grounds.
pub const LARGE_HOME_PREMIUM: f32 = 1.2;
/// What a m² of a large home's garden earns, as a share of a m² of its
/// floor: households who can pay for space pay for land around the house
/// too, so large houses go where land is plentiful and cheap.
pub const YARD_RENT_SHARE: f32 = 0.05;

pub const TEMPLATES: [Template; 9] = [
    // Flats.
    Template {
        ground: Use::Housing,
        upper: Use::Housing,
        min_floors: 1,
        max_floors: 30,
        detached: false,
        large: false,
    },
    // Shop with flats above: the classic main street building.
    Template {
        ground: Use::Retail,
        upper: Use::Housing,
        min_floors: 2,
        max_floors: 30,
        detached: false,
        large: false,
    },
    // A single-storey shop.
    Template {
        ground: Use::Retail,
        upper: Use::Retail,
        min_floors: 1,
        max_floors: 1,
        detached: false,
        large: false,
    },
    // Offices over shops.
    Template {
        ground: Use::Retail,
        upper: Use::Office,
        min_floors: 2,
        max_floors: 30,
        detached: false,
        large: false,
    },
    // Office building.
    Template {
        ground: Use::Office,
        upper: Use::Office,
        min_floors: 1,
        max_floors: 30,
        detached: false,
        large: false,
    },
    // Workshop or light industry.
    Template {
        ground: Use::Workshop,
        upper: Use::Workshop,
        min_floors: 1,
        max_floors: 2,
        detached: false,
        large: false,
    },
    // Live-work: workshop below, homes above.
    Template {
        ground: Use::Workshop,
        upper: Use::Housing,
        min_floors: 2,
        max_floors: 4,
        detached: false,
        large: false,
    },
    // A detached house in its yard.
    Template {
        ground: Use::Housing,
        upper: Use::Housing,
        min_floors: 1,
        max_floors: 2,
        detached: true,
        large: false,
    },
    // A large house in its grounds.
    Template {
        ground: Use::Housing,
        upper: Use::Housing,
        min_floors: 1,
        max_floors: 2,
        detached: true,
        large: true,
    },
];

/// A priced building option.
#[derive(Clone, Copy, Debug)]
pub struct Proposal {
    pub building: Building,
    pub value: f32,
    pub cost: f32,
    /// A detached house in its yard (see [`Template::detached`]).
    pub detached: bool,
}

impl Proposal {
    pub fn margin(&self) -> f32 {
        (self.value - self.cost) / self.cost.max(1.0)
    }
}

/// Most a shortage can raise rents, as a multiple of the region's.
pub const MAX_SCARCITY: f32 = 3.0;
/// Most a shortage can raise rents in a town with nothing standing yet:
/// tenants can live or open shop in the next town and drive in, so a
/// village's rents stay near the region's. Enough for a house, a shed or
/// a two-storey building on the best street to pay, not for a block of
/// flats or offices.
pub const NEW_TOWN_SCARCITY: f32 = 1.6;
/// Floor space of every use together that counts as one step of a town's
/// size in [`most_scarcity`]: about a hundred houses and their shops.
pub const ESTABLISHED_M2: f32 = 10_000.0;
/// How the most a shortage can raise rents grows with the town: a power
/// on its size, as rents in real towns rise with their population (the
/// bigger the place, the more is within reach of a home or shop in it,
/// and the further away the next town where tenants could go instead).
/// A village of a hundred houses lets at most at 1.8 times the region's,
/// a town of 3,000 homes at about 2.7, and only a town of some 6,000
/// homes reaches [`MAX_SCARCITY`]: so a village builds houses and
/// sheds, and walk-ups come once a town has grown.
pub const TOWN_SIZE_RENT_POWER: f32 = 0.15;

/// Expected income multiplier per use from citywide scarcity: rents move
/// with demand over supply, and once supply exceeds demand the extra space
/// also sits partly empty (occupancy = demand / supply).
pub fn scarcity(market: &Market, supply_m2: &[f32; 5]) -> [f32; 5] {
    let mut out = [1.0; 5];
    let most = most_scarcity(supply_m2);
    for u in 0..5 {
        // Nobody to rent to: space earns nothing.
        if market.demand_m2[u] <= 0.0 {
            out[u] = 0.0;
            continue;
        }
        let d = market.demand_m2[u].max(1.0);
        let s = supply_m2[u].max(1.0);
        let rent = (d / s).powf(market.scarcity_elasticity).clamp(0.2, most);
        let occupancy = (d / s).min(1.0);
        out[u] = rent * occupancy * market.rent_level[u];
    }
    out
}

/// The highest scarcity multiplier rents reach in a town with `supply_m2`
/// standing. A town with little standing competes with the region for
/// its tenants: they can live or open shop in the next town, so rents
/// rise far above the region's only once there is a real town to be
/// short of.
fn most_scarcity(supply_m2: &[f32; 5]) -> f32 {
    let town_m2: f32 = supply_m2.iter().sum();
    (NEW_TOWN_SCARCITY * (1.0 + town_m2 / ESTABLISHED_M2).powf(TOWN_SIZE_RENT_POWER))
        .min(MAX_SCARCITY)
}

/// How far house rents lean from the whole housing market's with houses'
/// own shortage or glut (see [`Stock::house_rent`]): a power on the
/// ratio of their shortage to the whole market's.
pub const HOUSE_LEAN: f32 = 0.3;
/// Most a house rent leans from the whole market's, either way.
pub const MOST_LEAN: f32 = 1.3;

/// How short one part of the housing market is, for comparing houses
/// with flats (see [`Stock::house_rent`]): rents move with demand over
/// supply, and space beyond demand sits partly empty, as in
/// [`scarcity`], but uncapped, so that where a new town's rents sit at
/// the most the region allows, houses can still be short while flats
/// stand empty. Counted from the share of demand that stands
/// ([`LEAN_FILL`] added), so a market with nothing built yet is as short
/// for houses as for flats.
fn lean_shortage(supply: f32, demand: f32, elasticity: f32) -> f32 {
    let fill = supply.max(0.0) / demand.max(1.0) + LEAN_FILL;
    fill.powf(-elasticity) * (1.0 / fill).min(1.0)
}

/// Share of demand added to what stands when comparing houses with flats
/// (see [`lean_shortage`]): the first few homes of either kind do not
/// swing rents.
pub const LEAN_FILL: f32 = 0.05;

/// Whether `b` is a house: one or two ordinary homes standing in a yard
/// (see [`Template::detached`]), as opposed to flats or a large home.
pub fn is_detached_house(b: &Building) -> bool {
    let h = b.floor_m2[Use::Housing.index()];
    h > 0.0
        && !b.has_large_homes()
        && b.floors <= 2
        && h >= b.total_floor_m2() - 0.5
        && b.total_floor_m2() <= DETACHED_MAX_M2 + 1.0
}

/// What stands in a town, as developers count it: floor area per use,
/// with large homes counted apart from ordinary housing, since they are
/// let to different households.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stock {
    pub m2: [f32; 5],
    pub large_homes: f32,
    /// Floor area of ordinary housing in houses (see
    /// [`is_detached_house`]); the rest of `m2`'s housing is flats.
    pub house_m2: f32,
}

impl Stock {
    pub fn of(land: &Land) -> Stock {
        let mut stock = Stock::default();
        for b in &land.buildings {
            stock.add(b, 1.0);
        }
        stock
    }

    /// Adds (`sign` 1) or removes (`sign` -1) a building.
    pub fn add(&mut self, b: &Building, sign: f32) {
        let housing = Use::Housing.index();
        for (u, a) in b.floor_m2.iter().enumerate() {
            if !(u == housing && b.has_large_homes()) {
                self.m2[u] += sign * a;
            }
        }
        if b.has_large_homes() {
            self.large_homes += sign * b.units(Use::Housing);
        }
        if is_detached_house(b) {
            self.house_m2 += sign * b.floor_m2[housing];
        }
    }

    /// House rent as a multiple of the whole housing market's (see
    /// [`Market::house_rent`]), from houses wanted and standing: families
    /// short of a house pay more for one. Flats lean the other way with
    /// their own glut or shortage (see [`Stock::flat_rent`]).
    pub fn house_rent(&self, market: &Market) -> f32 {
        let share = market.house_demand_share;
        if share <= 0.0 {
            return 1.0;
        }
        let h = Use::Housing.index();
        let e = market.scarcity_elasticity;
        let d = market.demand_m2[h];
        let whole = lean_shortage(self.m2[h], d, e);
        let house = lean_shortage(self.house_m2, d * share, e);
        // Houses and flats are near substitutes: a family short of a house
        // takes a large flat for a while, so house rent leans only partly
        // away from the whole market's.
        (house / whole)
            .powf(HOUSE_LEAN)
            .clamp(1.0 / MOST_LEAN, MOST_LEAN)
    }

    /// Flat rent as a multiple of the whole housing market's (see
    /// [`Market::flat_rent`]), from flats wanted (the households who do
    /// not want a house) and standing, leaning as house rent does. A
    /// small town where most households want a house of their own has
    /// few tenants for a block of flats, so its first blocks stand half
    /// let and the next one does not pay, however short homes are.
    pub fn flat_rent(&self, market: &Market) -> f32 {
        let share = market.house_demand_share;
        if share <= 0.0 {
            return 1.0;
        }
        let h = Use::Housing.index();
        let e = market.scarcity_elasticity;
        let d = market.demand_m2[h];
        let whole = lean_shortage(self.m2[h], d, e);
        let flats = lean_shortage(
            (self.m2[h] - self.house_m2).max(0.0),
            d * (1.0 - share).max(0.0),
            e,
        );
        (flats / whole)
            .powf(HOUSE_LEAN)
            .clamp(1.0 / MOST_LEAN, MOST_LEAN)
    }

    /// Large-home rent as a multiple of ordinary housing rent (see
    /// [`Market::large_home_rent`]): [`LARGE_HOME_PREMIUM`] while rich
    /// households want more large homes than stand, less once they are
    /// oversupplied (by the same response to demand over supply as every
    /// use). Rich households who find large homes too dear settle for
    /// flats, so a shortage does not push the premium higher.
    pub fn large_home_rent(&self, market: &Market) -> f32 {
        if market.large_home_demand <= 0.0 {
            return 0.0;
        }
        let ratio = market.large_home_demand / self.large_homes.max(1e-3);
        let filled = ratio.powf(market.scarcity_elasticity) * ratio.min(1.0);
        LARGE_HOME_PREMIUM * filled.min(1.0)
    }

    /// The market as a developer sees it now: scarcity per use, and the
    /// large-home rent set from this stock.
    pub fn pricing(&self, market: &Market) -> ([f32; 5], Market) {
        let scarce = scarcity(market, &self.m2);
        let house_rent = self.house_rent(market);
        let priced = Market {
            large_home_rent: self.large_home_rent(market),
            house_rent,
            flat_rent: self.flat_rent(market),
            ..market.clone()
        };
        (scarce, priced)
    }
}

/// Prices one template at one height on a parcel. `None` if the rules
/// make it impossible.
pub fn price(
    t: &Template,
    floors: u8,
    parcel_area: f32,
    rent: &[f32; 5],
    rules: &BuildRules,
    market: &Market,
) -> Option<Proposal> {
    if floors < t.min_floors || floors > t.max_floors || floors > rules.max_floors {
        return None;
    }
    // Footprint shrinks if surface parking is needed; try surface parking
    // first and fall back to structured parking.
    let coverage = if t.detached {
        rules.max_lot_coverage.min(DETACHED_COVERAGE)
    } else {
        rules.max_lot_coverage
    };
    let mut max_fp = parcel_area * coverage;
    if t.large {
        max_fp = max_fp.min(LARGE_HOME_M2 / floors as f32);
    } else if t.detached {
        max_fp = max_fp.min(DETACHED_MAX_M2 / floors as f32);
    }
    let far_fp = parcel_area * rules.max_far / floors as f32;
    let mut best: Option<Proposal> = None;
    for structured in [false, true] {
        // Fixed point: footprint depends on parking which depends on area.
        let mut fp = max_fp.min(far_fp);
        let mut spaces = 0.0;
        for _ in 0..4 {
            let (ground, upper) = (fp, fp * (floors - 1) as f32);
            let mut floor = [0.0f32; 5];
            floor[t.ground.index()] += ground;
            floor[t.upper.index()] += upper;
            let homes = if t.large {
                1.0
            } else {
                floor[Use::Housing.index()] / Use::Housing.m2_per_unit()
            };
            let commercial = floor[Use::Retail.index()]
                + floor[Use::Office.index()]
                + floor[Use::Workshop.index()];
            spaces = (homes * rules.parking_per_home
                + commercial / 100.0 * rules.parking_per_100m2_commercial)
                .ceil();
            if structured {
                break;
            }
            let free_land = parcel_area - spaces * 25.0;
            fp = fp.min(free_land.max(0.0)).min(max_fp).min(far_fp);
        }
        if fp < 40.0 || (t.large && fp * floors as f32 <= DETACHED_MAX_M2) {
            continue;
        }
        let mut floor = [0.0f32; 5];
        floor[t.ground.index()] += fp;
        floor[t.upper.index()] += fp * (floors - 1) as f32;
        // Sheds are far cheaper to build than flats or offices.
        let cost_factor = [1.0f32, 1.0, 1.1, 0.55, 1.0];
        let weighted: f32 = floor.iter().zip(cost_factor).map(|(a, f)| a * f).sum();
        let mut rent = *rent;
        let mut yard = 0.0;
        if t.detached && !t.large {
            rent[Use::Housing.index()] *= market.house_rent;
        } else if !t.large {
            rent[Use::Housing.index()] *= market.flat_rent;
        }
        if t.large {
            rent[Use::Housing.index()] *= market.large_home_rent;
            // Households who pay for space pay for the garden too.
            yard = (parcel_area - fp - spaces * 25.0).max(0.0)
                * YARD_RENT_SHARE
                * rent[Use::Housing.index()];
        }
        let income: f32 = (floor.iter().zip(rent).map(|(a, r)| a * r).sum::<f32>() + yard) * 0.7;
        // A building tax is a yearly charge proportional to value, so it
        // works like a higher capitalisation rate.
        let value = income / (market.cap_rate + market.building_tax_rate);
        let cost_m2 = if t.large {
            market.build_cost_m2 * LARGE_HOME_COST_FACTOR
        } else if t.detached {
            market.build_cost_m2 * DETACHED_COST_FACTOR
        } else {
            market.cost_m2(floors)
        };
        let parking_cost = if structured {
            spaces * market.structured_parking_cost
        } else {
            0.0
        };
        let cost = weighted * cost_m2 + parking_cost;
        let p = Proposal {
            building: Building {
                parcel: 0,
                footprint_m2: fp,
                floors,
                floor_m2: floor,
                parking: spaces as u32,
                built_day: 0,
                start_ms: 0,
                build_ms: 0,
                home_m2: if t.large { fp * floors as f32 } else { 0.0 },
                public: None,
            },
            value,
            cost,
            detached: t.detached,
        };
        if best.is_none_or(|b| p.value - p.cost > b.value - b.cost) {
            best = Some(p);
        }
    }
    best
}

/// What a [`Location::walk_parks`] score of 1 adds to the large-home
/// rent premium (see [`Market::large_home_rent`]): households who pay
/// for space pay most for green space nearby, so large houses gather
/// around parks while flats gather where the jobs and shops are.
pub const RICH_PARK_PREMIUM: f32 = 0.3;
/// What a [`Location::walk_services`] score of 1 adds to the large-home
/// rent premium: a good school within a walk matters most to families
/// who can choose where to live.
pub const RICH_SERVICE_PREMIUM: f32 = 0.2;

/// The market as the developer of parcel `p` sees it: the large-home
/// rent raised by the parks within a walk of the lot.
fn lot_market(market: &Market, loc: &Location, land: &Land, p: usize) -> Market {
    let parks = loc
        .walk_parks
        .get(land.parcels[p].node as usize)
        .copied()
        .unwrap_or(0.0);
    let services = loc
        .walk_services
        .get(land.parcels[p].node as usize)
        .copied()
        .unwrap_or(0.0);
    Market {
        large_home_rent: market.large_home_rent
            * (1.0 + RICH_PARK_PREMIUM * parks + RICH_SERVICE_PREMIUM * services),
        ..market.clone()
    }
}

/// Expected rent per m² for each use on parcel `p`: location rent at its
/// front door node, plus passing trade for shops, times citywide scarcity.
/// Workshop space earns nothing where no van can reach the door.
fn site_rent(
    loc: &Location,
    land: &Land,
    p: usize,
    scarce: &[f32; 5],
    market: &Market,
) -> [f32; 5] {
    let mut base = location_rent(loc, land.parcels[p].node as usize);
    let passers = loc.passers.get(p).copied().unwrap_or(0.0);
    base[Use::Retail.index()] += market.rent_per_passer_doubling * passing_trade(passers);
    let mut rent = [0.0; 5];
    for u in 0..5 {
        rent[u] = base[u] * scarce[u];
    }
    if !land.parcels[p].vehicle_access {
        rent[Use::Workshop.index()] = 0.0;
    }
    rent
}

/// Days after it was started that a building is too new to tear down:
/// its owner has just paid for it and its tenants have just moved in,
/// however much rents have risen since.
pub const MIN_REBUILD_AGE_DAYS: u32 = 10;

/// Whether the building is too new to give way on `day` (see
/// [`MIN_REBUILD_AGE_DAYS`]).
fn too_new(old: &Building, day: u32) -> bool {
    day < old.built_day + MIN_REBUILD_AGE_DAYS
}

/// Demolition and clearing cost per m² of the floor area torn down.
pub const DEMOLITION_COST_M2: f32 = 150.0;

/// Whether replacing `old` with `prop` pays: a developer who must earn
/// `need` on the new building can pay the owner more than the old
/// building is worth standing, after tearing it down. Old buildings give
/// way where rents have risen well past what they were built for, so a
/// town's first houses near a growing centre become flats.
fn replacing_pays(
    prop: &Proposal,
    old: &Building,
    rent: &[f32; 5],
    market: &Market,
    need: f32,
) -> bool {
    let mut rent = *rent;
    if old.has_large_homes() {
        rent[Use::Housing.index()] *= market.large_home_rent;
    } else if is_detached_house(old) {
        rent[Use::Housing.index()] *= market.house_rent;
    } else {
        rent[Use::Housing.index()] *= market.flat_rent;
    }
    let old_income: f32 = old
        .floor_m2
        .iter()
        .zip(rent)
        .map(|(a, r)| a * r)
        .sum::<f32>()
        * 0.7;
    let standing = old_income / (market.cap_rate + market.building_tax_rate);
    let residual =
        prop.value - prop.cost * (1.0 + need) - old.total_floor_m2() * DEMOLITION_COST_M2;
    residual >= standing
}

/// Adds the costs of the site: building on a slope, and the pioneer cost
/// on a lot with no built neighbour. Parcels without a street layout have
/// no neighbours and pay no pioneer cost.
fn site_costs(mut prop: Proposal, land: &Land, p: usize, market: &Market) -> Proposal {
    prop.cost *= 1.0 + market.slope_cost_per_grade * land.parcels[p].grade;
    if is_pioneer(land, p) {
        prop.cost *= 1.0 + market.pioneer_cost_share;
    }
    prop
}

/// The rules a project at `node` effectively builds to: the policy, with
/// parking raised to what tenants who drive will demand. A parking
/// minimum only bites where it asks for more than the market would build.
pub fn rules_at(rules: &BuildRules, loc: &Location, node: usize) -> BuildRules {
    let (home, commercial) = loc.market_parking(node);
    BuildRules {
        parking_per_home: rules.parking_per_home.max(home),
        parking_per_100m2_commercial: rules.parking_per_100m2_commercial.max(commercial),
        ..*rules
    }
}

/// The project a developer who needs the market's margin picks on a
/// parcel of `area` m² (see [`best_for`]).
pub fn best_proposal(
    area: f32,
    rent: &[f32; 5],
    rules: &BuildRules,
    market: &Market,
) -> Option<Proposal> {
    best_for(area, rent, rules, market, market.required_margin, |p| p)
}

/// The project a developer who needs margin `need` picks, after `site`
/// adds the lot's own costs: the most profitable one that earns that
/// margin. Picking the most profitable project outright chose, on many
/// lots, the tallest or largest one that made any profit at all, whose
/// margin was too thin to finance, and left the lot empty where a smaller
/// project would have paid. When nothing pays, the project that leaves
/// the most for the land once the margin is paid, value − cost × (1 +
/// need), the closest to paying.
fn best_for(
    area: f32,
    rent: &[f32; 5],
    rules: &BuildRules,
    market: &Market,
    need: f32,
    site: impl Fn(Proposal) -> Proposal,
) -> Option<Proposal> {
    let residual = |p: &Proposal| p.value - p.cost * (1.0 + need);
    let profit = |p: &Proposal| p.value - p.cost;
    let mut best: Option<Proposal> = None;
    let mut paying: Option<Proposal> = None;
    for t in &TEMPLATES {
        for floors in 1..=rules.max_floors {
            if let Some(prop) = price(t, floors, area, rent, rules, market).map(&site) {
                if residual(&prop) >= 0.0 && paying.is_none_or(|b| profit(&prop) > profit(&b)) {
                    paying = Some(prop);
                }
                if best.is_none_or(|b| residual(&prop) > residual(&b)) {
                    best = Some(prop);
                }
            }
        }
    }
    paying.or(best)
}

/// Rent rise within reach that landowners wait for: a lot is not sold for
/// a small building if a far bigger one would pay were rents this much
/// higher.
pub const HOLD_OUT_RENT_RISE: f32 = 0.05;

/// Whether the owner of a lot holds out instead of selling for `prop`:
/// a project with at least twice its floor area would pay if rents rose by
/// [`HOLD_OUT_RENT_RISE`]. Land close to paying for flats is worth more
/// than a house pays for it, so owners near the centre wait for flats
/// while lots far from that build houses now.
fn holds_out(
    prop: &Proposal,
    area: f32,
    rent: &[f32; 5],
    rules: &BuildRules,
    market: &Market,
    need: f32,
    site: impl Fn(Proposal) -> Proposal,
) -> bool {
    let higher = rent.map(|r| r * (1.0 + HOLD_OUT_RENT_RISE));
    best_for(area, &higher, rules, market, need, site).is_some_and(|b| {
        b.margin() >= need && b.building.total_floor_m2() >= 2.0 * prop.building.total_floor_m2()
    })
}

/// Summary of one development round.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoundReport {
    pub considered: usize,
    pub built: usize,
    pub added_m2: [f32; 5],
}

/// Runs one development round: developers look at a random `share` of
/// parcels plus every empty lot next to a building, take them best site
/// first, and build where profitable. Supply is updated as they go, so the
/// market tightens within a round and the weaker sites are left for later.
/// What a lot's developer would see today: the sums behind what stands
/// on it, or behind why it is empty. Read by the lot inspector; it runs
/// the same rules as [`develop`], so it explains decisions rather than
/// making them.
#[derive(Clone, Debug)]
pub struct Appraisal {
    pub area_m2: f32,
    /// Yearly rent per m² by use, after citywide scarcity.
    pub rent: [f32; 5],
    /// The scarcity multiplier on each use's rent (1 where supply meets
    /// demand, above 1 where space is short).
    pub scarcity: [f32; 5],
    /// Extra cost of this site as a share of construction cost: slope,
    /// and being first on an empty street.
    pub site_cost_share: f32,
    /// Neither neighbouring lot on the street is built.
    pub pioneer: bool,
    /// Profit over cost this lot's developers require before building
    /// (see [`required_margin_at`]).
    pub required_margin: f32,
    /// What a developer proposes here, site costs included: the most
    /// profitable project that earns the required margin, or, when none
    /// does, the one that comes closest (see [`best_proposal`]).
    pub proposal: Option<Proposal>,
    /// How much higher every rent would have to be, as a share, for some
    /// project to earn the required margin; 0 when one already does.
    pub rent_rise_needed: f32,
    /// What stands here now.
    pub standing: Option<Building>,
    pub verdict: Verdict,
}

/// The upshot of an [`Appraisal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Built, and replacing it would not pay.
    Stays,
    /// Built, and a new building would pay enough to replace it.
    WouldReplace,
    /// Empty, and the proposal pays: built once developers look at it,
    /// while demand lasts.
    WouldBuild,
    /// Empty: the proposal earns too thin a margin.
    TooThin,
    /// Empty: the proposal pays, but its owner holds out because a far
    /// bigger building would pay if rents rose a little (see
    /// [`HOLD_OUT_RENT_RISE`]).
    HoldsOut,
    /// Empty: no project fits the lot under the rules (too small, or
    /// parking takes the whole lot).
    NothingFits,
    /// The city keeps it (a park): no developer can buy it.
    Public,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Stays => "stays",
            Verdict::WouldReplace => "would_replace",
            Verdict::WouldBuild => "would_build",
            Verdict::TooThin => "too_thin",
            Verdict::HoldsOut => "holds_out",
            Verdict::NothingFits => "nothing_fits",
            Verdict::Public => "public",
        }
    }
}

/// The developer's sums for parcel `p` (see [`Appraisal`]).
pub fn appraise(
    land: &Land,
    loc: &Location,
    rules: &BuildRules,
    market: &Market,
    p: usize,
    day: u32,
) -> Appraisal {
    let (scarce, priced) = Stock::of(land).pricing(market);
    let priced = lot_market(&priced, loc, land, p);
    let market = &priced;
    let rent = site_rent(loc, land, p, &scarce, market);
    let area = land.parcels[p].area_m2;
    let site_rules = rules_at(rules, loc, land.parcels[p].node as usize);
    let site = |b: Proposal| site_costs(b, land, p, market);
    let need = required_margin_at(market, p);
    let proposal = best_for(area, &rent, &site_rules, market, need, site);
    // How far rents would have to rise for anything to pay.
    let pays = proposal.is_some_and(|b| b.margin() >= need);
    let mut rise = if pays { 0.0 } else { f32::INFINITY };
    if !pays {
        for t in &TEMPLATES {
            for floors in 1..=site_rules.max_floors {
                if let Some(prop) = price(t, floors, area, &rent, &site_rules, market).map(site) {
                    if prop.value > 0.0 {
                        // Value is proportional to rent, cost is not.
                        rise = rise.min(prop.cost * (1.0 + need) / prop.value - 1.0);
                    }
                }
            }
        }
    }
    let held = proposal
        .is_some_and(|b| pays && holds_out(&b, area, &rent, &site_rules, market, need, site));
    let standing = land.occupant[p].map(|b| land.buildings[b as usize]);
    let verdict = match (standing, proposal) {
        (Some(old), _) if old.public.is_some() => Verdict::Public,
        (Some(old), Some(prop))
            if pays
                && !held
                && !too_new(&old, day)
                && replacing_pays(&prop, &old, &rent, market, need) =>
        {
            Verdict::WouldReplace
        }
        (Some(_), _) => Verdict::Stays,
        (None, None) => Verdict::NothingFits,
        (None, Some(_)) if held => Verdict::HoldsOut,
        (None, Some(_)) if pays => Verdict::WouldBuild,
        (None, Some(_)) => Verdict::TooThin,
    };
    let plain = price_free_site(land, p, market);
    Appraisal {
        area_m2: area,
        rent,
        scarcity: scarce,
        site_cost_share: plain,
        pioneer: is_pioneer(land, p),
        required_margin: need,
        proposal,
        rent_rise_needed: if rise.is_finite() { rise } else { 0.0 },
        standing,
        verdict,
    }
}

/// Neither neighbouring lot on the street is built (and it has some).
fn is_pioneer(land: &Land, p: usize) -> bool {
    let [a, b] = land.neighbours[p];
    let built = |n: Option<u32>| n.is_some_and(|n| land.occupant[n as usize].is_some());
    (a.is_some() || b.is_some()) && !built(a) && !built(b)
}

/// The share [`site_costs`] adds to construction cost on parcel `p`.
fn price_free_site(land: &Land, p: usize, market: &Market) -> f32 {
    let unit = Proposal {
        building: Building {
            parcel: 0,
            footprint_m2: 0.0,
            floors: 0,
            floor_m2: [0.0; 5],
            parking: 0,
            built_day: 0,
            start_ms: 0,
            build_ms: 0,
            home_m2: 0.0,
            public: None,
        },
        value: 0.0,
        cost: 1.0,
        detached: false,
    };
    site_costs(unit, land, p, market).cost - 1.0
}

pub fn develop(
    land: &mut Land,
    loc: &Location,
    rules: &BuildRules,
    market: &Market,
    share: f64,
    day: u32,
    seed: u64,
) -> RoundReport {
    let mut rng = Rng::new(seed);
    let mut stock = Stock::of(land);
    let mut order: Vec<usize> = (0..land.parcels.len()).collect();
    for i in (1..order.len()).rev() {
        let j = rng.below(i as u64 + 1) as usize;
        order.swap(i, j);
    }
    let take = ((order.len() as f64) * share).ceil() as usize;
    order.truncate(take);
    // Land the city keeps (parks) is not for sale.
    order.retain(|&p| land.public_use(p).is_none());
    // Developers also look at every empty lot next door to a building:
    // streets fill in lot by lot, the way towns grow along their streets.
    let mut seen = vec![false; land.parcels.len()];
    for &p in &order {
        seen[p] = true;
    }
    let mut frontier: Vec<usize> = land
        .buildings
        .iter()
        .flat_map(|b| land.neighbours[b.parcel as usize])
        .flatten()
        .map(|p| p as usize)
        .filter(|&p| land.occupant[p].is_none())
        .collect();
    frontier.sort_unstable();
    for p in frontier {
        if !seen[p] {
            seen[p] = true;
            order.push(p);
        }
    }
    // The best sites go first: developers bid for the land that pays most,
    // so growth fills the most accessible streets lot by lot instead of
    // scattering. Ranked by what the best project leaves for the land, per
    // m² of it, at today's rents; ties keep the random order.
    let (scarce, priced) = stock.pricing(market);
    let mut ranked: Vec<(f32, usize)> = order
        .iter()
        .map(|&p| {
            let market = &lot_market(&priced, loc, land, p);
            let rent = site_rent(loc, land, p, &scarce, market);
            let area = land.parcels[p].area_m2;
            let rules = &rules_at(rules, loc, land.parcels[p].node as usize);
            let best = best_for(
                area,
                &rent,
                rules,
                market,
                required_margin_at(market, p),
                |b| site_costs(b, land, p, market),
            );
            let need = required_margin_at(market, p);
            let score = best.map_or(f32::MIN, |b| {
                (b.value - b.cost * (1.0 + need)) / area.max(1.0)
            });
            (score, p)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut report = RoundReport::default();
    for &(_, p) in &ranked {
        report.considered += 1;
        let (scarce, priced) = stock.pricing(market);
        let priced = lot_market(&priced, loc, land, p);
        let market = &priced;
        // Location is measured at the node the parcel's front door opens onto.
        let rent = site_rent(loc, land, p, &scarce, market);
        let area = land.parcels[p].area_m2;
        let site_rules = rules_at(rules, loc, land.parcels[p].node as usize);
        let Some(mut prop) = best_for(
            area,
            &rent,
            &site_rules,
            market,
            required_margin_at(market, p),
            |b| site_costs(b, land, p, market),
        ) else {
            continue;
        };
        if prop.margin() < required_margin_at(market, p) {
            continue;
        }
        if holds_out(
            &prop,
            area,
            &rent,
            &site_rules,
            market,
            required_margin_at(market, p),
            |b| site_costs(b, land, p, market),
        ) {
            continue;
        }
        // Redevelop only if the new building is worth far more than the old.
        if let Some(old) = land.occupant[p] {
            let old = land.buildings[old as usize];
            if too_new(&old, day)
                || !replacing_pays(&prop, &old, &rent, market, required_margin_at(market, p))
            {
                continue;
            }
            stock.add(&old, -1.0);
        }
        prop.building.parcel = p as u32;
        prop.building.built_day = day;
        stock.add(&prop.building, 1.0);
        for (u, a) in prop.building.floor_m2.iter().enumerate() {
            report.added_m2[u] += a;
        }
        land.build(prop.building);
        report.built += 1;
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn houses_fetch_more_while_short_and_less_in_a_glut() {
        let mut market = Market::default();
        let h = Use::Housing.index();
        market.demand_m2[h] = 10_000.0;
        market.house_demand_share = 0.4;
        let mut stock = Stock::default();
        stock.m2[h] = 10_000.0;
        stock.house_m2 = 0.0;
        assert!(
            stock.house_rent(&market) > 1.05,
            "no houses for the families who want one"
        );
        stock.house_m2 = 8_000.0;
        assert!(
            stock.house_rent(&market) < 0.95,
            "twice the houses families want"
        );
        stock.house_m2 = 4_000.0;
        assert!(
            (stock.house_rent(&market) - 1.0).abs() < 0.01,
            "as many houses as families want"
        );
        market.house_demand_share = 0.0;
        stock.house_m2 = 0.0;
        assert_eq!(
            stock.house_rent(&market),
            1.0,
            "one market when nobody says"
        );
    }

    fn flat_location(n: usize, v: f32) -> Location {
        Location {
            transit_jobs: vec![v; n],
            car_jobs: vec![v; n],
            walk_people: vec![v; n],
            walk_retail: vec![v; n],
            car_share: 0.7,
            margin: [0.0; 5],
            cars_per_household: 0.0,
            passers: Vec::new(),
            walk_parks: Vec::new(),
            walk_services: Vec::new(),
            service_m2_per_household: Vec::new(),
            noise_db: Vec::new(),
        }
    }

    #[test]
    fn houses_where_rents_are_low_flats_where_high() {
        let (rules, market) = (BuildRules::default(), Market::default());
        let homes_only = |r: f32| [r, 0.0, 0.0, 0.0, 0.0];
        let area = 14.0 * 28.0;
        // Rents that pay for a timber house but not for flats.
        let house = best_proposal(area, &homes_only(120.0), &rules, &market).expect("a house pays");
        let b = house.building;
        assert!(
            b.floors <= 2 && b.total_floor_m2() <= DETACHED_MAX_M2 + 0.1,
            "{b:?}"
        );
        assert!(b.footprint_m2 <= DETACHED_COVERAGE * area + 0.1);
        // Where rents are high, flats earn far more from the same lot.
        let flats = best_proposal(area, &homes_only(300.0), &rules, &market)
            .expect("flats pay")
            .building;
        assert!(
            flats.floors > 2 && flats.total_floor_m2() > 5.0 * DETACHED_MAX_M2,
            "{flats:?}"
        );
    }

    #[test]
    fn parking_minimum_shrinks_homes() {
        let rent = [300.0, 0.0, 0.0, 0.0, 0.0];
        let market = Market::default();
        let t = TEMPLATES[0];
        let free = price(&t, 4, 2_500.0, &rent, &BuildRules::default(), &market).unwrap();
        let strict = BuildRules {
            parking_per_home: 2.0,
            ..BuildRules::default()
        };
        let p = price(&t, 4, 2_500.0, &rent, &strict, &market).unwrap();
        let homes = |p: &Proposal| p.building.units(Use::Housing);
        assert!(homes(&p) < homes(&free) || p.cost > free.cost);
        assert!(p.value - p.cost < free.value - free.cost);
    }

    #[test]
    fn height_limit_respected() {
        let mut land = Land::one_parcel_per_node(200, 100.0);
        let loc = flat_location(200, 1.0);
        let rules = BuildRules {
            max_floors: 3,
            ..BuildRules::default()
        };
        let market = Market {
            demand_m2: [1e7; 5],
            ..Market::default()
        };
        develop(&mut land, &loc, &rules, &market, 1.0, 0, 1);
        assert!(!land.buildings.is_empty());
        assert!(land.buildings.iter().all(|b| b.floors <= 3));
    }

    #[test]
    fn parking_follows_car_dependence() {
        let mut loc = flat_location(3, 1.0);
        loc.cars_per_household = 1.2;
        // Node 0: walking and transit reach as much as driving.
        // Node 1: the car reaches twice as much. Node 2: no cars at all.
        loc.car_jobs = vec![1.0, 2.0, 0.0];
        loc.transit_jobs = vec![1.0, 1.0, 1.0];
        assert_eq!(loc.market_parking(0), (0.0, 0.0));
        assert_eq!(loc.market_parking(2), (0.0, 0.0));
        let (home, shop) = loc.market_parking(1);
        assert!((home - 0.6).abs() < 1e-6 && shop > 0.0);
        // A minimum above the market binds; one below it does not.
        let strict = BuildRules {
            parking_per_home: 1.0,
            ..BuildRules::default()
        };
        assert_eq!(rules_at(&strict, &loc, 1).parking_per_home, 1.0);
        assert!((rules_at(&BuildRules::default(), &loc, 1).parking_per_home - 0.6).abs() < 1e-6);
    }

    #[test]
    fn nothing_built_without_demand_or_location() {
        let mut land = Land::one_parcel_per_node(100, 100.0);
        let loc = flat_location(100, 0.0);
        let market = Market::default(); // zero demand
        let r = develop(&mut land, &loc, &BuildRules::default(), &market, 1.0, 0, 1);
        assert_eq!(r.built, 0);
    }

    #[test]
    fn scarcity_stops_overbuilding() {
        let mut land = Land::one_parcel_per_node(400, 100.0);
        let loc = flat_location(400, 0.8);
        let market = Market {
            demand_m2: [100_000.0, 10_000.0, 30_000.0, 10_000.0, 0.0],
            ..Market::default()
        };
        for round in 0..10 {
            develop(
                &mut land,
                &loc,
                &BuildRules::default(),
                &market,
                0.2,
                round,
                round as u64,
            );
        }
        let housing: f32 = land.buildings.iter().map(|b| b.floor_m2[0]).sum();
        assert!(
            housing < 2.0 * 100_000.0,
            "built {housing} m² for 100k m² of demand"
        );
        assert!(housing > 0.4 * 100_000.0, "built only {housing} m²");
    }

    /// The inspector's sums agree with what developers do: a lot it says
    /// would be built is built, as the building it proposed, and a lot it
    /// says is too thin or has nothing that fits stays empty.
    #[test]
    fn appraisal_matches_development() {
        let demand = [20_000.0, 2_000.0, 6_000.0, 2_000.0, 0.0];
        let market = Market {
            demand_m2: demand,
            ..Market::default()
        };
        let rules = BuildRules::default();
        let mut seen = std::collections::BTreeSet::new();
        let mut round = 0;
        for access in [0.0f32, 0.5, 1.0, 2.0, 3.0] {
            for block in [12.0f32, 40.0, 100.0] {
                // Space already let elsewhere, from short to glut.
                for supplied in [0.3f32, 0.9, 1.1, 2.0] {
                    round += 1;
                    let mut land = Land::one_parcel_per_node(2, block);
                    // Too small to rebuild, so only lot 0 is in play.
                    land.parcels[1].area_m2 = 10.0;
                    land.build(Building {
                        parcel: 1,
                        footprint_m2: 100.0,
                        floors: 1,
                        floor_m2: demand.map(|d| d * supplied),
                        parking: 0,
                        built_day: 0,
                        start_ms: 0,
                        build_ms: 0,
                        home_m2: 0.0,
                        public: None,
                    });
                    let loc = flat_location(2, access);
                    let a = appraise(&land, &loc, &rules, &market, 0, 100);
                    seen.insert(a.verdict.name());
                    develop(&mut land, &loc, &rules, &market, 1.0, 0, round);
                    let built = land.occupant[0].map(|b| land.buildings[b as usize]);
                    match a.verdict {
                        Verdict::WouldBuild => {
                            let b = built.expect("built as appraised");
                            let p = a.proposal.unwrap().building;
                            assert_eq!((b.floors, b.floor_m2), (p.floors, p.floor_m2));
                            assert_eq!(a.rent_rise_needed, 0.0);
                        }
                        Verdict::TooThin | Verdict::HoldsOut | Verdict::NothingFits => {
                            assert!(built.is_none(), "{a:?}")
                        }
                        v => panic!("an empty lot appraised as {v:?}"),
                    }
                    if let Some(b) = built {
                        let again = appraise(&land, &loc, &rules, &market, 0, 100);
                        assert_eq!(again.standing.map(|s| s.floors), Some(b.floors));
                        assert!(matches!(
                            again.verdict,
                            Verdict::Stays | Verdict::WouldReplace
                        ));
                    }
                }
            }
        }
        assert!(
            seen.contains("would_build") && seen.contains("too_thin"),
            "{seen:?}"
        );
    }

    #[test]
    fn developers_never_take_a_park() {
        // Rents high enough that anything pays, and every lot a park.
        let market = Market {
            demand_m2: [50_000.0, 5_000.0, 10_000.0, 5_000.0, 0.0],
            ..Market::default()
        };
        let mut land = Land::one_parcel_per_node(4, 60.0);
        for p in 0..4 {
            land.build(Building::park(p, 900.0, 0));
        }
        let mut loc = flat_location(4, 3.0);
        loc.walk_parks = vec![2.0; 4];
        let report = develop(&mut land, &loc, &BuildRules::default(), &market, 1.0, 5, 1);
        assert_eq!(report.built, 0);
        assert!(land.buildings.iter().all(|b| b.is_park()));
        assert_eq!(
            appraise(&land, &loc, &BuildRules::default(), &market, 0, 100).verdict,
            Verdict::Public
        );
        // Parks nearby lift home rents and nothing else.
        let with = location_rent(&loc, 0);
        loc.walk_parks.clear();
        let without = location_rent(&loc, 0);
        assert_eq!(
            with[Use::Housing.index()] - without[Use::Housing.index()],
            2.0 * PARK_RENT
        );
        assert_eq!(with[Use::Office.index()], without[Use::Office.index()]);
    }
}
