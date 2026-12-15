use lc_land::Use;
use lc_sim::{demo::demo_town, Landform};
fn main() {
    let mut c = demo_town(7, Landform::RiverValley, 6000.0, 1000.0);
    for d in 0..30 {
        let s = c.live_day(0.1);
        let n = c.network.node_count();
        let homes: f32 = c.land.floor_by_node(Use::Housing, n).iter().sum::<f32>() / Use::Housing.m2_per_unit();
        let vac: f32 = c.vacant_homes().iter().map(|h| h.max(0.0)).sum();
        let jobs: f32 = c.vacant_jobs().iter().map(|h| h.max(0.0)).sum();
        if d % 3 == 0 || d < 4 {
            println!("day {} hh {} people {} buildings {} homes {:.0} vacant {:.0} vacant_jobs {:.0} trips {}",
                c.day(), c.population.household_count(), c.population.person_count(), c.land.buildings.len(), homes, vac, jobs, c.trips.len());
        }
        let _ = s;
    }
}
