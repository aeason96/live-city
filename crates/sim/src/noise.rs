//! Road traffic noise at every node: how loud the street corner is, in
//! dB, from all the traffic within earshot.
//!
//! Each street open to cars is a line source whose level 10 m away grows
//! with its traffic (10 dB for ten times as many vehicles) and its speed
//! (about 7.5 dB for twice as fast), as in standard road-noise models
//! (e.g. CoRTN). It is modelled as point sources every [`STEP_M`] along
//! the street, so a long straight road falls off by 3 dB per doubling of
//! distance and its end or a short street by more; ground and buildings
//! take a further [`EXCESS_DB_PER_M`]. Levels are day-evening-night
//! averages, roughly: a quiet residential street is about 50 dB, a busy
//! avenue 65 to 70 dB at the kerb, an expressway 75 to 85 dB.

use lc_network::streetmap::StreetKind;
use lc_network::{Graph, Profile};

/// Point sources are this far apart along a street, metres.
pub const STEP_M: f32 = 10.0;
/// Nothing further than this is heard, metres.
pub const EARSHOT_M: f32 = 400.0;
/// Closest a source counts as, metres: the depth of a sidewalk and a
/// front yard.
pub const MIN_DIST_M: f32 = 8.0;
/// Attenuation by the ground and obstacles on top of spreading, dB per m.
pub const EXCESS_DB_PER_M: f32 = 0.01;
/// Level 10 m from one direction of a street carrying one vehicle a day
/// at 50 km/h, dB.
pub const BASE_DB: f32 = 28.0;
/// Level with no traffic at all: wind, birds and the town far off.
pub const BACKGROUND_DB: f32 = 40.0;

/// Vehicles a day one direction of a street carries that the town's own
/// people do not: through traffic, lorries and vans, visitors. The
/// simulation drives only residents and commuters, so a new expressway
/// would otherwise sound empty; a real one carries tens of thousands of
/// vehicles a day whatever the town beside it.
pub fn through_volume(kind: StreetKind) -> f32 {
    match kind {
        StreetKind::Local => 30.0,
        StreetKind::Avenue => 1_500.0,
        StreetKind::Expressway => 20_000.0,
        _ => 0.0,
    }
}

/// Level 10 m from a street carrying `vehicles` a day one way at
/// `speed_kmh`, dB.
pub fn source_db(vehicles: f32, speed_kmh: f32) -> f32 {
    if vehicles <= 0.0 {
        return f32::NEG_INFINITY;
    }
    BASE_DB + 10.0 * vehicles.log10() + 25.0 * (speed_kmh.max(10.0) / 50.0).log10()
}

/// Noise at every node, dB. `volume` is the town's own vehicles a day
/// per edge (the last traffic day's), or empty before there is one;
/// [`through_volume`] is added to it.
pub fn node_noise_db(network: &Graph, volume: &[u32]) -> Vec<f32> {
    noise_with(network, volume, EXCESS_DB_PER_M, through_volume)
}

fn noise_with(
    network: &Graph,
    volume: &[u32],
    excess_db_per_m: f32,
    through: fn(StreetKind) -> f32,
) -> Vec<f32> {
    let pos = network.positions();
    let n = network.node_count();
    // Point sources: position and acoustic power, such that an endless
    // straight row of them is heard at the street's level 10 m away.
    let mut sources: Vec<([f32; 2], f32)> = Vec::new();
    for u in 0..n as u32 {
        for i in network.edge_range(u) {
            let e = network.edge(i);
            let Some(ms) = e.travel_ms(Profile::Car) else {
                continue;
            };
            let own = if volume.len() == network.edge_count() {
                volume[i] as f32
            } else {
                0.0
            };
            let vehicles = own + through(StreetKind::of_edge(e));
            let len = e.length_m as f32;
            let speed = len / (ms.max(1) as f32 / 1000.0) * 3.6;
            let db = source_db(vehicles, speed);
            if !db.is_finite() || len <= 0.0 {
                continue;
            }
            // An endless row of sources `s` apart, each of power P, gives
            // P / (4 s d) at distance d.
            let power = 10f32.powf(db / 10.0) * 4.0 * STEP_M * 10.0;
            let (a, b) = (pos[u as usize], pos[e.to as usize]);
            let steps = (len / STEP_M).ceil().max(1.0) as usize;
            for k in 0..steps {
                let t = (k as f32 + 0.5) / steps as f32;
                let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                sources.push((p, power * len / (steps as f32 * STEP_M)));
            }
        }
    }
    // Sources by grid cell, in a sorted map so sums never depend on hash order.
    let cell = |p: [f32; 2]| ((p[0] / 50.0).floor() as i32, (p[1] / 50.0).floor() as i32);
    let mut cells: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
    for (i, s) in sources.iter().enumerate() {
        cells.entry(cell(s.0)).or_default().push(i);
    }
    let reach = (EARSHOT_M / 50.0).ceil() as i32;
    let background = 10f32.powf(BACKGROUND_DB / 10.0);
    (0..n)
        .map(|v| {
            let at = pos[v];
            let (cx, cy) = cell(at);
            let mut energy = background as f64;
            for dx in -reach..=reach {
                for dy in -reach..=reach {
                    let Some(list) = cells.get(&(cx + dx, cy + dy)) else {
                        continue;
                    };
                    for &i in list {
                        let (p, power) = sources[i];
                        let d = (p[0] - at[0]).hypot(p[1] - at[1]);
                        if d > EARSHOT_M {
                            continue;
                        }
                        let d = d.max(MIN_DIST_M);
                        let excess = 10f32.powf(-excess_db_per_m * d / 10.0);
                        energy += (power / (4.0 * std::f32::consts::PI * d * d) * excess) as f64;
                    }
                }
            }
            (10.0 * energy.log10()) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::{EdgeSpec, Modes};

    /// A straight two-way road 2 km long along y = 0, with nodes every
    /// 100 m, plus a lone node at (1000, `far`).
    fn road(speed_mps: f32, far: f32) -> Graph {
        let mut pos: Vec<[f32; 2]> = (0..=20).map(|i| [i as f32 * 100.0, 0.0]).collect();
        pos.push([1000.0, far]);
        let mut edges = Vec::new();
        for i in 0..20u32 {
            for (a, b) in [(i, i + 1), (i + 1, i)] {
                edges.push(EdgeSpec {
                    from: a,
                    to: b,
                    length_m: 100.0,
                    speed_mps,
                    modes: Modes::CAR,
                });
            }
        }
        Graph::from_edges(pos.len(), &edges).with_positions(pos)
    }

    #[test]
    fn a_long_road_falls_off_three_db_per_doubling() {
        // Oracle: an endless line source is 3 dB quieter at twice the
        // distance, without excess attenuation; a 2 km road is close to
        // endless seen from 20 to 80 m off its middle.
        let volume = 20_000;
        let at = |d: f32, excess: f32| {
            let g = road(50.0 / 3.6, d);
            let vol = vec![volume; g.edge_count()];
            noise_with(&g, &vol, excess, |_| 0.0)[21]
        };
        // The part of the line within earshot, seen from d: intensity
        // goes as the angle it subtends over d.
        let line = |d: f32| {
            10.0 * ((EARSHOT_M * EARSHOT_M - d * d).sqrt() / d).atan().log10() - 10.0 * d.log10()
        };
        let (l20, l40, l80) = (at(20.0, 0.0), at(40.0, 0.0), at(80.0, 0.0));
        assert!(
            (l20 - l40 - (line(20.0) - line(40.0))).abs() < 0.1,
            "{l20} {l40}"
        );
        assert!(
            (l40 - l80 - (line(40.0) - line(80.0))).abs() < 0.1,
            "{l40} {l80}"
        );
        assert!((line(20.0) - line(40.0) - 3.0).abs() < 0.3);
        // Ground and obstacles take more the further off.
        assert!(at(80.0, EXCESS_DB_PER_M) < l80 - EXCESS_DB_PER_M * 80.0 + 0.01);
        // Both directions at 10 m: the source level of each, plus 3 dB.
        let l10 = at(10.0, 0.0);
        let want = source_db(volume as f32, 50.0) + 3.0;
        assert!((l10 - want).abs() < 0.5, "{l10} vs {want}");
    }

    #[test]
    fn faster_and_busier_is_louder_and_nothing_is_background() {
        let g = road(100.0 / 3.6, 30.0);
        let none =
            |g: &Graph, v: u32| noise_with(g, &vec![v; g.edge_count()], EXCESS_DB_PER_M, |_| 0.0);
        let quiet = none(&g, 0);
        assert!((quiet[21] - BACKGROUND_DB).abs() < 0.01);
        let busy = none(&g, 10_000);
        let busier = none(&g, 100_000);
        assert!((busier[21] - busy[21] - 10.0).abs() < 0.2);
        let slow = none(&road(50.0 / 3.6, 30.0), 10_000);
        assert!((busy[21] - slow[21] - 25.0 * 2f32.log10()).abs() < 0.2);
        // Out of earshot.
        let far = none(&road(100.0 / 3.6, 1_000.0), 100_000);
        // An expressway is never silent: through traffic.
        assert!(node_noise_db(&g, &[])[21] > 70.0);
        assert!((far[21] - BACKGROUND_DB).abs() < 0.01);
    }
}
