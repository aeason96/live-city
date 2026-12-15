//! Synthetic test cities for tests and benchmarks.

use crate::rng::Rng;
use crate::{EdgeSpec, Graph, Modes, NodeId};

/// A `width` x `height` street grid with 100 m blocks.
///
/// - Every street allows walking and cycling.
/// - Every 5th line is a 50 km/h avenue open to cars; other streets are
///   30 km/h local streets, and a share of them (chosen by `seed`) are
///   car-free.
/// - Every 20th row is a car-only 100 km/h expressway. People on foot can
///   cross it on any cross street but cannot walk along it.
///
/// All edges are two-way. Node id = `y * width + x`.
pub fn grid_city(width: u32, height: u32, seed: u64) -> Graph {
    let mut rng = Rng::new(seed);
    let walk_bike = Modes::WALK | Modes::BIKE;
    let id = |x: u32, y: u32| -> NodeId { y * width + x };
    let mut specs = Vec::new();
    let mut add_both = |a: NodeId, b: NodeId, length_m: f32, speed_mps: f32, modes: Modes| {
        specs.push(EdgeSpec {
            from: a,
            to: b,
            length_m,
            speed_mps,
            modes,
        });
        specs.push(EdgeSpec {
            from: b,
            to: a,
            length_m,
            speed_mps,
            modes,
        });
    };
    // Returns (speed m/s, modes) for a street on grid line `line`.
    let street = |rng: &mut Rng, line: u32, is_row: bool| -> (f32, Modes) {
        if is_row && line.is_multiple_of(20) && line > 0 {
            (27.8, Modes::CAR)
        } else if line.is_multiple_of(5) {
            (13.9, Modes::CAR | walk_bike)
        } else if rng.below(10) < 2 {
            (8.3, walk_bike)
        } else {
            (8.3, Modes::CAR | walk_bike)
        }
    };
    for y in 0..height {
        for x in 0..width {
            if x + 1 < width {
                let (speed, modes) = street(&mut rng, y, true);
                add_both(id(x, y), id(x + 1, y), 100.0, speed, modes);
            }
            if y + 1 < height {
                let (speed, modes) = street(&mut rng, x, false);
                add_both(id(x, y), id(x, y + 1), 100.0, speed, modes);
            }
        }
    }
    let positions = (0..width * height)
        .map(|n| [(n % width) as f32 * 100.0, (n / width) as f32 * 100.0])
        .collect();
    Graph::from_edges((width * height) as usize, &specs).with_positions(positions)
}

/// A random sparse directed graph for property tests.
pub fn random_graph(nodes: u32, edges: u32, seed: u64) -> Graph {
    let mut rng = Rng::new(seed);
    let all = [Modes::WALK, Modes::BIKE, Modes::CAR];
    let specs: Vec<EdgeSpec> = (0..edges)
        .map(|_| {
            let mut modes = all[rng.below(3) as usize];
            if rng.below(2) == 0 {
                modes = modes | all[rng.below(3) as usize];
            }
            EdgeSpec {
                from: rng.below(nodes as u64) as NodeId,
                to: rng.below(nodes as u64) as NodeId,
                length_m: (1 + rng.below(500)) as f32,
                speed_mps: (1 + rng.below(30)) as f32,
                modes,
            }
        })
        .collect();
    Graph::from_edges(nodes as usize, &specs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_positions_match_edge_lengths() {
        let g = grid_city(7, 5, 3);
        let pos = g.positions();
        assert_eq!(pos.len(), g.node_count());
        for a in 0..g.node_count() {
            for e in g.out_edges(a as NodeId) {
                let [ax, ay] = pos[a];
                let [bx, by] = pos[e.to as usize];
                let d = ((ax - bx).powi(2) + (ay - by).powi(2)).sqrt();
                assert_eq!(d.round() as u32, e.length_m);
            }
        }
    }
}
