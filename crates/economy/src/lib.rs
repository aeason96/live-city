//! City budget and policy levers.
//!
//! Policies are plain numbers. The simulation copies them into the inputs
//! the models already read (fares into mode choice, height limits into
//! developers, and so on), so every effect a policy has emerges from
//! behaviour rather than from a scripted bonus.

/// Every lever the player can pull, in one place.
/// Levers missing from a save or layout file take their defaults.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Policies {
    // Transport pricing.
    /// Money per transit trip.
    pub transit_fare: f64,
    /// Money charged per car trip for public parking at the destination.
    pub parking_price: f64,
    /// Added cost per hour of driving (fuel tax).
    pub fuel_tax_per_hour: f64,

    // Building rules.
    pub max_floors: u8,
    pub max_far: f32,
    pub max_lot_coverage: f32,
    pub parking_per_home: f32,
    pub parking_per_100m2_commercial: f32,

    // Taxes.
    /// Yearly tax on the value of buildings, as a share of value.
    pub building_tax_rate: f32,
    /// Yearly tax on the value of land, as a share of value.
    pub land_tax_rate: f32,
    /// What the city raises a year per resident besides property and
    /// income taxes: its share of sales taxes and the region's grants.
    /// With the income tax it pays, in a town of ordinary incomes, for
    /// the services residents use (see
    /// [`Costs::services_per_resident_year`]), so streets, transit and
    /// public buildings are what the property taxes must cover.
    pub local_tax_per_resident_year: f64,
    /// Yearly local income tax, as a share of households' income: a town
    /// of better-paid people raises more. Saves from before it was kept
    /// have none, their per-resident tax already counting it.
    #[serde(default)]
    pub income_tax_rate: f32,
}

impl Default for Policies {
    fn default() -> Self {
        // A middle-of-the-road town, neither a car suburb nor a city
        // centre, so the player can push it either way: mid-rise height
        // and bulk (6 floors, floor area ratio 4, 70% of the lot) and an
        // ordinary fare. No parking
        // minimums: developers still build the parking their tenants who
        // drive demand (see `lc_land::develop::rules_at`); a minimum on
        // top is the player's choice, and it would make narrow lots
        // unbuildable.
        Policies {
            transit_fare: 2.0,
            parking_price: 1.0,
            fuel_tax_per_hour: 0.0,
            max_floors: 6,
            max_far: 4.0,
            max_lot_coverage: 0.7,
            parking_per_home: 0.0,
            parking_per_100m2_commercial: 0.0,
            building_tax_rate: 0.01,
            land_tax_rate: 0.0,
            // With 2% of incomes (about 28k a resident a year) this is
            // about the 1,500 a resident the city's services cost.
            local_tax_per_resident_year: 950.0,
            income_tax_rate: 0.02,
        }
    }
}

/// Unit costs of running the city.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Costs {
    /// Maintenance per lane-km of road per year.
    pub road_lane_km_year: f64,
    /// Maintenance per lane-km of bridge per year: decks, bearings,
    /// inspections and corrosion make bridges far dearer than roads.
    pub bridge_lane_km_year: f64,
    /// Transit operating cost per vehicle-hour.
    pub transit_vehicle_hour: f64,
    /// Services (schools, police, parks) per resident per year.
    pub services_per_resident_year: f64,
    /// Share of parking charges that go to the city (on-street and public
    /// garages); the rest is private.
    pub public_parking_share: f64,
    /// Upkeep per m² of park per year: mowing, planting, paths, benches.
    #[serde(default = "default_park_m2_year")]
    pub park_m2_year: f64,
    /// Running cost per m² of the city's schools, libraries and clinics
    /// per year: staff, heating, books and medicines.
    #[serde(default = "default_civic_m2_year")]
    pub civic_m2_year: f64,
}

fn default_civic_m2_year() -> f64 {
    150.0
}

fn default_park_m2_year() -> f64 {
    3.0
}

impl Default for Costs {
    fn default() -> Self {
        Costs {
            road_lane_km_year: 25_000.0,
            bridge_lane_km_year: 200_000.0,
            transit_vehicle_hour: 120.0,
            services_per_resident_year: 1_500.0,
            public_parking_share: 0.5,
            park_m2_year: default_park_m2_year(),
            civic_m2_year: default_civic_m2_year(),
        }
    }
}

/// What the city earns and spends, per day.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DailyBudget {
    pub building_tax: f64,
    /// Sales and income taxes and grants, per resident (see
    /// [`Policies::local_tax_per_resident_year`]).
    pub local_tax: f64,
    /// Local income tax (see [`Policies::income_tax_rate`]).
    pub income_tax: f64,
    pub land_tax: f64,
    pub fares: f64,
    pub parking: f64,
    pub fuel_tax: f64,
    pub roads: f64,
    pub transit: f64,
    pub services: f64,
    pub parks: f64,
    /// Schools, libraries and clinics.
    pub civic: f64,
}

impl DailyBudget {
    pub fn income(&self) -> f64 {
        self.building_tax
            + self.local_tax
            + self.income_tax
            + self.land_tax
            + self.fares
            + self.parking
            + self.fuel_tax
    }

    pub fn spending(&self) -> f64 {
        self.roads + self.transit + self.services + self.parks + self.civic
    }

    pub fn balance(&self) -> f64 {
        self.income() - self.spending()
    }
}

/// Everything the budget is computed from, gathered by the simulation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BudgetInputs {
    pub building_value: f64,
    pub land_value: f64,
    pub transit_trips: u64,
    pub car_trips: u64,
    pub car_hours: f64,
    pub road_lane_km: f64,
    /// Lane-km of streets on bridges, all of which the city maintains.
    pub bridge_lane_km: f64,
    pub transit_vehicle_hours: f64,
    pub residents: u64,
    /// Yearly income of all resident households.
    pub household_income: f64,
    /// Area of the city's parks, m².
    pub park_m2: f64,
    /// Floor area of the city's schools, libraries and clinics, m².
    pub civic_m2: f64,
}

/// Computes one day's budget.
pub fn daily_budget(p: &Policies, c: &Costs, i: &BudgetInputs) -> DailyBudget {
    let per_day = 1.0 / 365.0;
    DailyBudget {
        building_tax: i.building_value * p.building_tax_rate as f64 * per_day,
        local_tax: i.residents as f64 * p.local_tax_per_resident_year * per_day,
        income_tax: i.household_income * p.income_tax_rate as f64 * per_day,
        land_tax: i.land_value * p.land_tax_rate as f64 * per_day,
        fares: i.transit_trips as f64 * p.transit_fare,
        parking: i.car_trips as f64 * p.parking_price * c.public_parking_share,
        fuel_tax: i.car_hours * p.fuel_tax_per_hour,
        roads: (i.road_lane_km * c.road_lane_km_year + i.bridge_lane_km * c.bridge_lane_km_year)
            * per_day,
        transit: i.transit_vehicle_hours * c.transit_vehicle_hour,
        services: i.residents as f64 * c.services_per_resident_year * per_day,
        parks: i.park_m2 * c.park_m2_year * per_day,
        civic: i.civic_m2 * c.civic_m2_year * per_day,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fares_and_taxes_add_up() {
        let p = Policies {
            land_tax_rate: 0.02,
            ..Policies::default()
        };
        let i = BudgetInputs {
            building_value: 365e6,
            land_value: 365e6,
            transit_trips: 1_000,
            car_trips: 2_000,
            car_hours: 500.0,
            road_lane_km: 365.0,
            bridge_lane_km: 0.0,
            transit_vehicle_hours: 100.0,
            residents: 3_650,
            household_income: 36.5e6,
            park_m2: 3_650.0,
            civic_m2: 365.0,
        };
        let b = daily_budget(&p, &Costs::default(), &i);
        let close = |x: f64, y: f64| assert!((x - y).abs() < 0.01, "{x} vs {y}");
        close(b.building_tax, 10_000.0);
        close(b.land_tax, 20_000.0);
        close(b.fares, 2_000.0);
        close(b.parking, 1_000.0);
        close(b.roads, 25_000.0);
        close(b.transit, 12_000.0);
        close(b.services, 15_000.0);
        close(b.parks, 30.0);
        close(b.civic, 150.0);
        close(b.local_tax, 9_500.0);
        close(b.income_tax, 2_000.0);
        close(b.balance(), 44_500.0 - 52_180.0);
    }
}
