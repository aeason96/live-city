//! Save files from the command line: make a town to start from, and run
//! any save (from the viewer's Download, or made here) headless.

use lc_sim::scenario::Metrics;
use lc_sim::{save, City, Landform};
use std::path::Path;

/// Reads a save file, with the reason it could not be read.
pub fn read(path: &Path) -> Result<City, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    save::load(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes `city` to `path`, labelled like the viewer's saves so the viewer
/// lists it with a name and day.
pub fn write(city: &City, name: &str, path: &Path) -> Result<(), String> {
    let label = format!(
        "{{\"name\":{:?},\"savedAt\":0,\"day\":{},\"people\":{},\"households\":{},\"buildings\":{},\"clock\":0,\"traffic\":false,\"kind\":\"demo\",\"seed\":{}}}",
        name,
        city.day(),
        city.population.person_count(),
        city.population.household_count(),
        city.land.buildings.len(),
        city.seed,
    );
    std::fs::write(path, save::save(city, &label)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes `city` as a layout file if `path` ends in `.json`, else as a save.
pub fn write_any(city: &City, name: &str, path: &Path) -> Result<(), String> {
    if path.extension().is_some_and(|e| e == "json") {
        let json = lc_sim::layout::to_json(city, name)?;
        std::fs::write(path, json).map_err(|e| format!("{}: {e}", path.display()))
    } else {
        write(city, name, path)
    }
}

/// A generated demo town on `landform` (0 flat .. 5 coast, as in the
/// viewer), grown `days` days, the size the viewer shows.
pub fn demo(seed: u64, landform: usize, days: u32) -> City {
    let form = Landform::ALL
        .get(landform)
        .copied()
        .unwrap_or(Landform::Flat);
    let mut city = lc_sim::demo::demo_town(seed, form, 6_000.0, 1_000.0);
    city.record_drives = true;
    for _ in 0..days {
        city.grow_day(0.1);
    }
    city
}

/// The numbers worth watching after a day of a running city.
pub fn day_metrics(city: &City) -> Metrics {
    let mut m = Metrics::default();
    m.set("day", city.day() as f64);
    m.set("households", city.population.household_count() as f64);
    m.set("people", city.population.person_count() as f64);
    m.set("buildings", city.land.buildings.len() as f64);
    m.set("trips", city.trips.len() as f64);
    if let Some(s) = &city.last_day {
        m.set("car_trips", s.car_trips as f64);
        m.set("mean_car_minutes", s.mean_car_minutes);
        m.set("congestion_index", s.congestion_index());
    }
    m.set("budget_balance", city.budget().balance());
    m
}
