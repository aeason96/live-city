use lc_network::Modes;
use lc_sim::scenario::sandbox_town;
use lc_sim::City;
fn report(name: &str, city: &City) {
    let pos = city.network.positions();
    let mut c = [0.0f32; 2];
    let mut tot = 0.0f32;
    for b in &city.land.buildings {
        let p = pos[city.land.parcels[b.parcel as usize].node as usize];
        let f: f32 = b.floor_m2.iter().sum();
        c[0] += p[0] * f; c[1] += p[1] * f; tot += f;
    }
    c[0] /= tot; c[1] /= tot;
    let land: f64 = city.land.buildings.iter().map(|b| city.land.parcels[b.parcel as usize].area_m2 as f64).sum();
    print!("land/hh {:4.0} m2  ", land / city.population.household_count() as f64);
    let (mut fw, mut fd, mut near) = (0.0f64, 0.0f64, 0.0f64);
    let mut floors = 0.0;
    for b in &city.land.buildings {
        let p = pos[city.land.parcels[b.parcel as usize].node as usize];
        let d = ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt() as f64;
        let f: f64 = b.floor_m2.iter().map(|x| *x as f64).sum();
        fw += f;
        fd += f * d;
        if d <= 600.0 { near += f; }
        floors += b.floors as f64;
    }
    println!("{name:10} hh {:5} bldg {:4} floors {:.2} dist {:5.0} m within600 {:.2} car_share {:.2}",
        city.population.household_count(), city.land.buildings.len(), floors / city.land.buildings.len() as f64, fd / fw, near / fw, city.car_share());
}
fn main() {
    let which = std::env::args().nth(1).unwrap();
    let mut city = sandbox_town(5);
    match which.as_str() {
        "fast" => { city.rebuild_streets(|_, _, e| e.modes.contains(Modes::CAR).then(|| (100.0 / 3.6, e.modes))); }
        "carfree" => { city.rebuild_streets(|_, _, e| e.modes.contains(Modes::CAR).then(|| (e.length_m as f32 / (e.car_ms.max(1) as f32 / 1000.0), Modes::from_bits(e.modes.bits() & !Modes::CAR.bits())))); }
        _ => {}
    }
    for _ in 0..60 { city.grow_day(0.1); }
    report(&which, &city);
    let loc = city.location();
    let mut deps: Vec<f32> = city.land.parcels.iter().map(|p| loc.car_dependence(p.node as usize)).collect();
    deps.sort_by(|a, b| a.total_cmp(b));
    let houses = city.land.buildings.iter().filter(|b| b.floors <= 2 && b.floor_m2[0] > 0.0 && b.footprint_m2 <= 0.36 * city.land.parcels[b.parcel as usize].area_m2).count();
    println!("{which} houses {houses}");
    let parking: u32 = city.land.buildings.iter().map(|b| b.parking).sum();
    println!("{which} dependence p10 {:.2} p50 {:.2} p90 {:.2}; parking spaces {parking}", deps[deps.len()/10], deps[deps.len()/2], deps[deps.len()*9/10]);
    for u in 0..1 {
        let mut v: Vec<f32> = city.land.parcels.iter().map(|p| lc_land::develop::location_rent(&loc, p.node as usize)[u]).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
        println!("{which} use {u}: p10 {:.0} p50 {:.0} p90 {:.0} p99 {:.0} max {:.0}", at(0.1), at(0.5), at(0.9), at(0.99), at(1.0));
    }
}
