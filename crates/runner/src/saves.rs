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
        "{{\"name\":{:?},\"savedAt\":0,\"day\":{},\"people\":{},\"households\":{},\"buildings\":{},\"clock\":0,\"traffic\":false,\"kind\":\"demo\",\"seed\":{}{}}}",
        name,
        city.day(),
        city.population.person_count(),
        city.population.household_count(),
        city.land.buildings.len(),
        city.seed,
        // The land, numbered as the viewer's land menu, so it shows it.
        city.terrain
            .as_ref()
            .and_then(|t| t.source)
            .and_then(|s| Landform::ALL.iter().position(|&f| f == s.landform))
            .map_or(String::new(), |i| format!(",\"landform\":{i}")),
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
    let mut city = lc_sim::demo::demo_town(
        seed,
        form,
        lc_sim::layout::MAP_SIDE_M,
        lc_sim::layout::MAP_MARGIN_M,
    );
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
    let (homes, vacancy) = city.home_vacancy();
    m.set("homes", homes as f64);
    m.set("vacancy", vacancy as f64);
    m.set("trips", city.trips.len() as f64);
    if let Some(s) = &city.last_day {
        m.set("car_trips", s.car_trips as f64);
        m.set("mean_car_minutes", s.mean_car_minutes);
        m.set("congestion_index", s.congestion_index());
    }
    m.set("budget_balance", city.budget().balance());
    m
}

/// Grows every showcase city (or just `only`) from its layout file in
/// `from`: [`lc_sim::showcase::Showcase::days`] days of growth. Writes
/// `<id>.livecity` to `to`, and `index.json` listing them for the viewer.
/// With `only` set to an id, grows just that city and writes no index
/// (so several can grow at once); `only` = `index` writes just the index.
pub fn showcases(from: &Path, to: &Path, only: Option<&str>) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut index = Vec::new();
    for s in lc_sim::showcase::all() {
        let file = format!("{}.livecity", s.id);
        if only.is_none_or(|id| id == s.id) {
            let path = from.join(format!("{}.json", s.id));
            let json =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut city = lc_sim::layout::build_json(&json)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            // Grown only: the viewer works out the first day's traffic
            // when it opens, and the file stays a third the size.
            for _ in 0..s.days {
                city.grow_day(0.1);
            }
            write(&city, s.name, &to.join(&file))?;
            let size = std::fs::metadata(to.join(&file))
                .map(|m| m.len())
                .unwrap_or(0);
            // How much of the floor space stands in buildings 10 floors
            // or more: how much of a tower town it grew into.
            let (mut total, mut tall) = (0f32, 0f32);
            for b in &city.land.buildings {
                let m2: f32 = b.floor_m2.iter().sum();
                total += m2;
                if b.floors >= 10 {
                    tall += m2;
                }
            }
            let tallest = city.land.buildings.iter().map(|b| b.floors).max();
            println!(
                "{}: day {}, {} people, {} buildings (tallest {} floors, {:.0}% of floor space 10+ floors), {} KB",
                s.id,
                city.day(),
                city.population.person_count(),
                city.land.buildings.len(),
                tallest.unwrap_or(0),
                100.0 * tall / total.max(1.0),
                size / 1024
            );
        }
        index.push(format!(
            "  {{\"id\": {:?}, \"name\": {:?}, \"blurb\": {:?}, \"land\": {:?}, \"days\": {}, \"file\": {:?}}}",
            s.id,
            s.name,
            s.blurb,
            format!("{:?}", s.landform),
            s.days,
            file
        ));
    }
    if only.is_some_and(|o| o != "index") {
        // One of several growing side by side: the index is written once,
        // after them all.
        return Ok(());
    }
    let list = format!("[\n{}\n]\n", index.join(",\n"));
    std::fs::write(to.join("index.json"), list).map_err(|e| format!("{}: {e}", to.display()))
}
