//! A ready-made town laid out to fit the land: the "Demo town" of the
//! viewer, on generated terrain.
//!
//! The town is a street grid turned to a seeded angle around the flattest,
//! driest spot near the middle of the map. A street is laid only where the
//! land allows: not on steep slopes, not through water. Avenues (every
//! fourth line) may cross short stretches of water on bridges; local
//! streets stop at the shore. The town's edge wanders, streets cut off from
//! the main town are left out, and trams and a bus run along the avenues.
//! Everything follows from the seed, so the same seed and land always give
//! the same town.

use crate::{City, LineSpec, StreetKind, Terrain};
use lc_network::rng::Rng;
use lc_network::terrain::Landform;
use lc_network::NodeId;
use lc_transit::Vehicle;

/// Steepest street the town builds, rise over run.
pub const MAX_STREET_GRADE: f32 = 0.12;
/// Longest stretch of water an avenue bridges, metres.
pub const MAX_BRIDGE_M: f32 = 300.0;
/// Export jobs the demo town starts with.
const BASE_JOBS: u32 = 3_000;

type P = [f32; 2];

/// A demo town on generated land of `form` covering `[0, size_m]²` (the
/// land reaches `margin_m` beyond it on every side).
pub fn demo_town(seed: u64, form: Landform, size_m: f32, margin_m: f32) -> City {
    let terrain = Terrain::generate(
        seed,
        form,
        [-margin_m, -margin_m],
        size_m + 2.0 * margin_m,
        25.0,
    );
    town_on(seed, terrain, size_m)
}

/// A demo town laid out on `terrain`, within `[0, size_m]²`.
pub fn town_on(seed: u64, terrain: Terrain, size_m: f32) -> City {
    let mut rng = Rng::new(seed ^ 0xD3E0_7041_5EED_C17E);
    let centre = find_centre(&terrain, size_m, &mut rng);
    let angle = rng.unit_f64() as f32 * std::f32::consts::FRAC_PI_2;
    let (u, v) = ([angle.cos(), angle.sin()], [-angle.sin(), angle.cos()]);
    let block = [
        100.0 + 40.0 * rng.unit_f64() as f32,
        100.0 + 40.0 * rng.unit_f64() as f32,
    ];
    // The town's edge: about 1.4 km out, wandering with direction.
    let reach = 1_400.0;
    let phases: Vec<f32> = (0..3)
        .map(|_| rng.unit_f64() as f32 * std::f32::consts::TAU)
        .collect();
    let edge = |p: P| -> bool {
        let (dx, dy) = (p[0] - centre[0], p[1] - centre[1]);
        let phi = dy.atan2(dx);
        let wobble = 0.16 * (2.0 * phi + phases[0]).sin()
            + 0.1 * (3.0 * phi + phases[1]).sin()
            + 0.06 * (5.0 * phi + phases[2]).sin();
        dx.hypot(dy) <= reach * (0.8 + wobble)
    };
    let at = |a: f32, b: f32| -> P {
        [
            centre[0] + u[0] * a + v[0] * b,
            centre[1] + u[1] * a + v[1] * b,
        ]
    };
    let inside = |p: P| p.iter().all(|&c| (150.0..=size_m - 150.0).contains(&c));

    let mut city = City::blank(seed, BASE_JOBS);
    city.set_terrain(Some(terrain));
    let terrain = city.terrain.clone().expect("just set");
    let mut map = city.street_map.take().expect("a blank city has a map");
    let n = (reach * 1.3 / block[0].min(block[1])).ceil() as i32;
    // Lines along u (k = 0) and along v (k = 1), each at offset i blocks.
    for k in 0..2 {
        let (along, across) = (block[k], block[1 - k]);
        for i in -n..=n {
            let kind = if i % 4 == 0 {
                StreetKind::Avenue
            } else {
                StreetKind::Local
            };
            let point = |j: i32| {
                let (a, b) = (j as f32 * along, i as f32 * across);
                if k == 0 {
                    at(a, b)
                } else {
                    at(b, a)
                }
            };
            let ok: Vec<bool> = (-n..n)
                .map(|j| {
                    let (p, q) = (point(j), point(j + 1));
                    inside(p) && inside(q) && edge(p) && edge(q) && fits(&terrain, p, q)
                })
                .collect();
            let wet: Vec<bool> = (-n..n)
                .map(|j| crosses_water(&terrain, point(j), point(j + 1)))
                .collect();
            // Avenues bridge short stretches of water between dry land.
            let mut usable: Vec<bool> = ok.iter().zip(&wet).map(|(&o, &w)| o && !w).collect();
            if kind == StreetKind::Avenue {
                let mut j = 0;
                while j < wet.len() {
                    if !wet[j] {
                        j += 1;
                        continue;
                    }
                    let start = j;
                    while j < wet.len() && wet[j] {
                        j += 1;
                    }
                    let span = (j - start) as f32 * along;
                    let landed = start > 0 && j < wet.len() && usable[start - 1] && usable[j];
                    if landed && span <= MAX_BRIDGE_M && ok[start..j].iter().all(|&o| o) {
                        usable[start..j].iter_mut().for_each(|x| *x = true);
                    }
                }
            }
            // Draw each run of usable segments as one street.
            let mut j = 0;
            while j < usable.len() {
                if !usable[j] {
                    j += 1;
                    continue;
                }
                let start = j;
                while j < usable.len() && usable[j] {
                    j += 1;
                }
                let (a, b) = (start as i32 - n, j as i32 - n);
                map.draw(point(a), point(b), kind);
            }
        }
    }
    // An end snapped to a nearby junction can pull a local street over
    // the water's edge: only avenues bridge.
    let nodes = map.nodes.clone();
    map.streets.retain(|s| {
        s.kind == StreetKind::Avenue
            || !crosses_water(&terrain, nodes[s.a as usize], nodes[s.b as usize])
    });
    keep_largest_component(&mut map);
    prune_dead_ends(&mut map, 3);
    city.street_map = Some(map);
    city.rebuild_network();

    // Trams along the two central avenues and a bus on a parallel one.
    let lines = [
        ("Tram 1", Vehicle::Tram, 0usize, 0i32, 6u32),
        ("Tram 2", Vehicle::Tram, 1, 0, 6),
        ("Bus 3", Vehicle::Bus, 0, 4, 10),
        ("Bus 4", Vehicle::Bus, 1, -4, 10),
    ];
    for (name, vehicle, k, i, headway_min) in lines {
        let (dir, off) = if k == 0 { (u, v) } else { (v, u) };
        let offset = i as f32 * block[1 - k];
        let stops = stops_along(&city, centre, dir, off, offset, 400.0);
        if stops.len() >= 3 {
            city.place_station(stops[0], vehicle);
            city.add_line(LineSpec {
                name: name.into(),
                vehicle,
                stops,
                headway_min,
            });
        }
    }
    // The ready-made town is the starting point: nothing to undo.
    city.history.clear();
    city
}

/// The flattest, driest spot near the middle of the map, scored on a
/// 100 m lattice with a little seeded variety.
fn find_centre(t: &Terrain, size_m: f32, rng: &mut Rng) -> P {
    let mid = size_m / 2.0;
    let mut best = ([mid, mid], f32::MAX);
    let steps = 30;
    for a in -steps..=steps {
        for b in -steps..=steps {
            let p = [mid + a as f32 * 50.0, mid + b as f32 * 50.0];
            if t.is_water(p) {
                continue;
            }
            // Water and steep ground within 500 m make a poor centre.
            let mut wet = 0;
            let mut steep = 0f32;
            for r in [150.0f32, 350.0, 500.0] {
                for s in 0..8 {
                    let ang = s as f32 * std::f32::consts::FRAC_PI_4;
                    let q = [p[0] + r * ang.cos(), p[1] + r * ang.sin()];
                    wet += t.is_water(q) as u32;
                    steep += t.slope_at(q);
                }
            }
            let dist = (p[0] - mid).hypot(p[1] - mid);
            let score = steep / 24.0 * 20.0
                + t.slope_at(p) * 20.0
                + wet as f32 * 0.08
                + dist / 1_500.0
                + rng.unit_f64() as f32 * 0.15;
            if score < best.1 {
                best = (p, score);
            }
        }
    }
    best.0
}

/// Can a street run from `p` to `q`: gentle enough end to end and along
/// the way? Water is judged separately.
fn fits(t: &Terrain, p: P, q: P) -> bool {
    // Every 20 m or so, the climb since the last sample stays gentle; over
    // water the deck runs level, so only the shore ends count.
    let len = (q[0] - p[0]).hypot(q[1] - p[1]).max(1.0);
    let steps = (len / 20.0).ceil().max(1.0) as usize;
    let piece = len / steps as f32;
    let at = |s: usize| {
        let f = s as f32 / steps as f32;
        [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f]
    };
    let mut last: Option<(usize, f32)> = None;
    for s in 0..=steps {
        let x = at(s);
        if t.is_water(x) {
            continue;
        }
        let h = t.ground_at(x);
        if let Some((k, hk)) = last {
            if (h - hk).abs() / (piece * (s - k) as f32) > MAX_STREET_GRADE {
                return false;
            }
        }
        last = Some((s, h));
    }
    true
}

/// Does the straight line from `p` to `q` touch water? Checked every metre,
/// finer than [`City::is_bridge`], so a street the town keeps dry is never
/// taken for a bridge.
fn crosses_water(t: &Terrain, p: P, q: P) -> bool {
    let steps = (q[0] - p[0]).hypot(q[1] - p[1]).ceil().max(1.0) as usize;
    (0..=steps).any(|s| {
        let f = s as f32 / steps as f32;
        t.is_water([p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f])
    })
}

/// Removes every street not joined to the largest connected group of
/// streets, so the town is one piece.
fn keep_largest_component(map: &mut crate::StreetMap) {
    let n = map.nodes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for s in &map.streets {
        let (a, b) = (
            root(&mut parent, s.a as usize),
            root(&mut parent, s.b as usize),
        );
        if a != b {
            parent[a.max(b)] = a.min(b);
        }
    }
    let mut size = vec![0usize; n];
    for s in &map.streets {
        size[root(&mut parent, s.a as usize)] += 1;
    }
    let Some(main) = (0..n).max_by_key(|&r| (size[r], std::cmp::Reverse(r))) else {
        return;
    };
    map.streets
        .retain(|s| root(&mut parent, s.a as usize) == main);
}

/// Trims stubs: streets that end in nothing where the town's edge cut the
/// grid, up to `rounds` segments deep.
fn prune_dead_ends(map: &mut crate::StreetMap, rounds: usize) {
    for _ in 0..rounds {
        let mut degree = vec![0u32; map.nodes.len()];
        for s in &map.streets {
            degree[s.a as usize] += 1;
            degree[s.b as usize] += 1;
        }
        let before = map.streets.len();
        map.streets
            .retain(|s| degree[s.a as usize] > 1 && degree[s.b as usize] > 1);
        if map.streets.len() == before {
            break;
        }
    }
}

/// Nodes on the line `centre + offset·off + s·dir`, in order of `s`, about
/// `spacing_m` apart: stops for a line down that avenue.
fn stops_along(city: &City, centre: P, dir: P, off: P, offset: f32, spacing_m: f32) -> Vec<NodeId> {
    let pos = city.network.positions();
    let mut on: Vec<(f32, NodeId)> = (0..pos.len() as NodeId)
        .filter(|&n| !city.network.out_edges(n).is_empty())
        .filter_map(|n| {
            let p = pos[n as usize];
            let (dx, dy) = (p[0] - centre[0], p[1] - centre[1]);
            let across = dx * off[0] + dy * off[1] - offset;
            (across.abs() < 1.0).then(|| (dx * dir[0] + dy * dir[1], n))
        })
        .collect();
    on.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // The avenue may break where the land did not allow it: run only along
    // its longest unbroken stretch, so the line never jumps a gap.
    let map = city.street_map.as_ref().expect("a demo town has a map");
    let mut best: &[(f32, NodeId)] = &[];
    let mut start = 0;
    for k in 1..=on.len() {
        let joined = k < on.len() && map.find(on[k - 1].1, on[k].1).is_some();
        if !joined {
            let run = &on[start..k];
            let length = |r: &[(f32, NodeId)]| r.last().map_or(0.0, |l| l.0 - r[0].0);
            if length(run) > length(best) {
                best = run;
            }
            start = k;
        }
    }
    let mut stops = Vec::new();
    let mut last = f32::MIN;
    for (k, &(s, n)) in best.iter().enumerate() {
        // Stops about `spacing_m` apart, and one at the far end.
        if s - last >= spacing_m || (k + 1 == best.len() && s - last >= spacing_m / 2.0) {
            stops.push(n);
            last = s;
        }
    }
    stops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_towns_fit_the_land() {
        for (seed, form) in [
            (1, Landform::RiverValley),
            (2, Landform::Lakes),
            (3, Landform::Highlands),
            (11, Landform::Highlands),
        ] {
            let city = demo_town(seed, form, 6_000.0, 1_000.0);
            let t = city.terrain.as_ref().unwrap();
            let map = city.street_map.as_ref().unwrap();
            assert!(
                map.streets.len() > 300,
                "{form:?}: {} streets",
                map.streets.len()
            );
            assert!(
                city.lines.len() >= 2,
                "{form:?}: {} lines",
                city.lines.len()
            );
            assert!(!city.can_undo());
            let h = &city.node_heights;
            for s in &map.streets {
                let len = map.length(s).max(1.0);
                let grade = (h[s.b as usize] - h[s.a as usize]).abs() / len;
                assert!(grade <= MAX_STREET_GRADE + 0.01, "{form:?}: grade {grade}");
                if city.is_bridge(s.a, s.b) {
                    assert_eq!(
                        s.kind,
                        StreetKind::Avenue,
                        "{form:?}: only avenues bridge water"
                    );
                }
            }
            // Each line runs along one unbroken avenue: between consecutive
            // stops, the straight line stays on streets (never over a gap).
            for line in &city.lines {
                for w in line.stops.windows(2) {
                    let (p, q) = (map.nodes[w[0] as usize], map.nodes[w[1] as usize]);
                    let walk = lc_network::dijkstra(&city.network, w[0], lc_network::Profile::Car)
                        [w[1] as usize];
                    assert!(walk.is_some(), "{form:?}: {} stops not joined", line.name);
                    let straight = (q[0] - p[0]).hypot(q[1] - p[1]);
                    let mut on_street = true;
                    for k in 1..20 {
                        let f = k as f32 / 20.0;
                        let x = [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f];
                        let near = map.streets.iter().any(|s| {
                            let (a, b) = (map.nodes[s.a as usize], map.nodes[s.b as usize]);
                            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                            let t = (((x[0] - a[0]) * dx + (x[1] - a[1]) * dy)
                                / (dx * dx + dy * dy).max(1e-6))
                            .clamp(0.0, 1.0);
                            (x[0] - a[0] - t * dx).hypot(x[1] - a[1] - t * dy) < 1.0
                        });
                        on_street &= near;
                    }
                    assert!(
                        on_street,
                        "{form:?}: {} jumps a gap over {straight} m",
                        line.name
                    );
                }
            }
            // One piece: every street reachable from every other on foot.
            let from = map.streets[0].a;
            let reach = lc_network::dijkstra(&city.network, from, lc_network::Profile::Walk);
            assert!(map.streets.iter().all(|s| reach[s.a as usize].is_some()));
            assert!(city.land.parcels.iter().all(|p| !t.is_water(p.front[0])));
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_town() {
        let a = demo_town(5, Landform::Hills, 6_000.0, 1_000.0);
        let b = demo_town(5, Landform::Hills, 6_000.0, 1_000.0);
        let c = demo_town(6, Landform::Hills, 6_000.0, 1_000.0);
        assert_eq!(a.street_map, b.street_map);
        assert_eq!(a.lines, b.lines);
        assert_ne!(a.street_map, c.street_map);
    }
}
