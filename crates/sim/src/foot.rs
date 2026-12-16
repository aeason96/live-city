//! People walking and cycling through the day, for a viewer to show.
//!
//! Walking and cycling do not congest in this model, so a person's
//! position follows from the route and the free-flow time of each edge.
//! Routes are flattened into a few shared `Vec`s (one entry per node), so
//! recording a day allocates nothing per trip.

use lc_agents::{TravelMode, Trip};
use lc_movement::{Signals, Time};
use lc_network::{ChQuery, ContractionHierarchy, Graph, NodeId, Profile};

/// How a recorded person travels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FootMode {
    Walk,
    Bike,
}

/// Every walking and cycling trip of a day with its route and timing.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RecordedFoot {
    /// Index into the day's trips, per recorded trip.
    pub trip: Vec<u32>,
    pub depart: Vec<Time>,
    pub mode: Vec<FootMode>,
    /// Trip `i`'s nodes are `nodes[start[i]..start[i + 1]]`.
    start: Vec<u32>,
    nodes: Vec<NodeId>,
    /// Time since departure at which the trip reaches each node.
    at_ms: Vec<u32>,
    /// How long the trip then waits at each node for a walk signal or a
    /// green light before going on.
    wait_ms: Vec<u32>,
}

/// Walking trips along each edge of `graph` in a day: every trip made on
/// foot, routed on the `walk` router as people walk it, counted once on
/// each edge it uses (edges are one-way, so each direction of a street
/// counts its own). Trips are routed in parallel; counts are whole numbers
/// summed, so the result never depends on the number of threads.
pub fn walk_volume(graph: &Graph, walk: &ContractionHierarchy, trips: &[Trip]) -> Vec<u32> {
    use rayon::prelude::*;
    let edges = graph.edge_count();
    trips
        .par_chunks(2048)
        .fold(
            || vec![0u32; edges],
            |mut count, chunk| {
                let mut q = ChQuery::new(walk);
                for t in chunk {
                    if t.mode != TravelMode::Walk || t.from == t.to {
                        continue;
                    }
                    let Some(route) = q.route(t.from, t.to) else {
                        continue;
                    };
                    for w in route.nodes.windows(2) {
                        if let Some(e) = graph.find_edge(w[0], w[1], Profile::Walk, None) {
                            count[e] += 1;
                        }
                    }
                }
                count
            },
        )
        .reduce(
            || vec![0u32; edges],
            |mut a, b| {
                for (x, y) in a.iter_mut().zip(b) {
                    *x += y;
                }
                a
            },
        )
}

/// Someone walking or cycling at a moment: the edge they are on (from,
/// to) and how far along it, 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OnFoot {
    pub trip: u32,
    pub mode: FootMode,
    pub from: NodeId,
    pub to: NodeId,
    pub frac: f32,
}

impl RecordedFoot {
    /// Routes every walking and cycling trip on the walk and bike routers
    /// of `graph`. Trips with no route, or that start where they end, are
    /// left out: nobody is seen moving.
    ///
    /// At a signalised junction along the way, walkers wait for the walk
    /// signal of the direction they leave in, and cyclists for the green
    /// of the direction they arrive from (see [`lc_movement::signals`]).
    pub fn record(
        graph: &Graph,
        walk: &ContractionHierarchy,
        bike: &ContractionHierarchy,
        trips: &[Trip],
        signals: &Signals,
    ) -> RecordedFoot {
        let pos = graph.positions();
        let mut out = RecordedFoot {
            start: vec![0],
            ..Default::default()
        };
        let mut qw = ChQuery::new(walk);
        let mut qb = ChQuery::new(bike);
        for (i, t) in trips.iter().enumerate() {
            let (mode, profile, q) = match t.mode {
                TravelMode::Walk => (FootMode::Walk, Profile::Walk, &mut qw),
                TravelMode::Bike => (FootMode::Bike, Profile::Bike, &mut qb),
                _ => continue,
            };
            if t.from == t.to {
                continue;
            }
            let Some(route) = q.route(t.from, t.to) else {
                continue;
            };
            let mut elapsed = 0u32;
            let n = route.nodes.len();
            for (k, &node) in route.nodes.iter().enumerate() {
                if k > 0 {
                    let e = graph
                        .find_edge(route.nodes[k - 1], node, profile, None)
                        .expect("route edge exists");
                    elapsed += graph.edge(e).travel_ms(profile).expect("usable edge");
                }
                let mut wait = 0;
                if k > 0 && k + 1 < n {
                    if let Some(plan) = signals.at(node) {
                        let dir = |a: NodeId, b: NodeId| {
                            let (a, b) = (pos[a as usize], pos[b as usize]);
                            [b[0] - a[0], b[1] - a[1]]
                        };
                        let at = t.depart + elapsed as Time;
                        wait = match mode {
                            FootMode::Walk => {
                                plan.wait_ms(plan.phase_of(dir(node, route.nodes[k + 1])), at, true)
                            }
                            FootMode::Bike => plan.wait_ms(
                                plan.phase_of(dir(route.nodes[k - 1], node)),
                                at,
                                false,
                            ),
                        };
                    }
                }
                out.nodes.push(node);
                out.at_ms.push(elapsed);
                out.wait_ms.push(wait);
                elapsed += wait;
            }
            out.trip.push(i as u32);
            out.depart.push(t.depart);
            out.mode.push(mode);
            out.start.push(out.nodes.len() as u32);
        }
        out
    }

    pub fn len(&self) -> usize {
        self.trip.len()
    }

    pub fn is_empty(&self) -> bool {
        self.trip.is_empty()
    }

    /// The nodes recorded trip `i` passes, in order.
    pub fn route(&self, i: usize) -> &[NodeId] {
        &self.nodes[self.start[i] as usize..self.start[i + 1] as usize]
    }

    /// Door-to-door time of recorded trip `i`, ms, waits at signals
    /// included.
    pub fn duration_ms(&self, i: usize) -> u32 {
        self.at_ms[self.start[i + 1] as usize - 1]
    }

    /// Total time trip `i` spent waiting at signals, ms.
    pub fn signal_wait_ms(&self, i: usize) -> u32 {
        self.wait_ms[self.start[i] as usize..self.start[i + 1] as usize]
            .iter()
            .sum()
    }

    /// Everyone walking or cycling at `t` (ms since midnight).
    pub fn at(&self, t: Time) -> Vec<OnFoot> {
        self.slowed(t, 1.0)
    }

    /// Everyone as a viewer shows them in slow motion: each sets off at
    /// their departure time but moves `slow` times slower (see
    /// `RecordedDrive::cars_slowed`).
    pub fn slowed(&self, t: Time, slow: f64) -> Vec<OnFoot> {
        let slow = slow.max(1.0);
        let mut out = Vec::new();
        for i in 0..self.len() {
            let depart = self.depart[i];
            if t < depart {
                continue;
            }
            let into = ((t - depart) as f64 / slow) as Time;
            let (a, b) = (self.start[i] as usize, self.start[i + 1] as usize);
            let times = &self.at_ms[a..b];
            if into >= *times.last().expect("a route has nodes") as Time {
                continue;
            }
            // The first node reached after `into`; the person is on the
            // edge that ends there, or still waiting to leave the node
            // before it.
            let k = times.partition_point(|&m| m as Time <= into);
            let t0 = times[k - 1] as Time + self.wait_ms[a + k - 1] as Time;
            if into < t0 {
                // Waiting at the kerb at the end of the edge they came in on.
                out.push(OnFoot {
                    trip: self.trip[i],
                    mode: self.mode[i],
                    from: self.nodes[a + k - 2],
                    to: self.nodes[a + k - 1],
                    frac: 1.0,
                });
                continue;
            }
            let t1 = times[k] as Time;
            out.push(OnFoot {
                trip: self.trip[i],
                mode: self.mode[i],
                from: self.nodes[a + k - 1],
                to: self.nodes[a + k],
                frac: ((into - t0) as f32 / (t1 - t0).max(1) as f32).min(1.0),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_agents::ActivityKind;
    use lc_network::synthetic::grid_city;
    use lc_network::{dijkstra, rng::Rng};

    fn trip(from: NodeId, to: NodeId, depart: Time, mode: TravelMode) -> Trip {
        Trip {
            person: 0,
            from,
            to,
            depart,
            mode,
            expected_ms: 0,
            purpose: ActivityKind::Work,
        }
    }

    #[test]
    fn walk_volume_counts_shortest_walks_edge_by_edge() {
        let g = grid_city(12, 12, 5);
        let walk = ContractionHierarchy::build(&g, Profile::Walk);
        let mut rng = Rng::new(9);
        let n = g.node_count() as u64;
        let trips: Vec<Trip> = (0..5000)
            .map(|k| {
                let mode = [TravelMode::Walk, TravelMode::Bike, TravelMode::Car][k % 3];
                trip(rng.below(n) as NodeId, rng.below(n) as NodeId, 0, mode)
            })
            .collect();
        let vol = walk_volume(&g, &walk, &trips);
        assert_eq!(vol.len(), g.edge_count());
        // Oracle: the walking time the counts add up to is the sum of
        // Dijkstra's shortest walks, whichever of equal routes was taken.
        let counted: u64 = vol
            .iter()
            .enumerate()
            .map(|(e, &c)| c as u64 * g.edge(e).travel_ms(Profile::Walk).unwrap_or(0) as u64)
            .sum();
        let best: u64 = trips
            .iter()
            .filter(|t| t.mode == TravelMode::Walk)
            .map(|t| dijkstra(&g, t.from, Profile::Walk)[t.to as usize].expect("connected grid"))
            .sum();
        assert_eq!(counted, best);
        // The same routes as the viewer's record, edge for edge.
        let bike = ContractionHierarchy::build(&g, Profile::Bike);
        let rec = RecordedFoot::record(&g, &walk, &bike, &trips, &Signals::default());
        let mut seen = vec![0u32; g.edge_count()];
        for i in 0..rec.len() {
            if rec.mode[i] == FootMode::Walk {
                for w in rec.route(i).windows(2) {
                    seen[g.find_edge(w[0], w[1], Profile::Walk, None).unwrap()] += 1;
                }
            }
        }
        assert_eq!(vol, seen);
    }

    #[test]
    fn walkers_follow_the_shortest_path_in_its_time() {
        let g = grid_city(12, 12, 5);
        let walk = ContractionHierarchy::build(&g, Profile::Walk);
        let bike = ContractionHierarchy::build(&g, Profile::Bike);
        let mut rng = Rng::new(3);
        let n = g.node_count() as u64;
        let trips: Vec<Trip> = (0..60)
            .map(|k| {
                let mode = [TravelMode::Walk, TravelMode::Bike, TravelMode::Car][k % 3];
                trip(
                    rng.below(n) as NodeId,
                    rng.below(n) as NodeId,
                    8 * 3_600_000 + k as Time * 1000,
                    mode,
                )
            })
            .collect();
        let rec = RecordedFoot::record(&g, &walk, &bike, &trips, &Signals::default());
        assert!(rec.len() > 30, "walk and bike trips recorded, cars not");
        for i in 0..rec.len() {
            let t = &trips[rec.trip[i] as usize];
            assert_ne!(t.mode, TravelMode::Car);
            // Oracle: the recorded door-to-door time is Dijkstra's.
            let profile = if t.mode == TravelMode::Walk {
                Profile::Walk
            } else {
                Profile::Bike
            };
            let best = dijkstra(&g, t.from, profile)[t.to as usize].expect("connected grid");
            assert_eq!(rec.duration_ms(i) as u64, best);
            // On the street at departure, gone on arrival.
            let on = |at: Time| rec.at(at).into_iter().find(|p| p.trip == rec.trip[i]);
            let first = on(t.depart).expect("leaves at departure");
            assert_eq!((first.from, first.frac), (t.from, 0.0));
            let last = on(t.depart + rec.duration_ms(i) as Time - 1).expect("still going");
            assert_eq!(last.to, t.to);
            assert!(on(t.depart + rec.duration_ms(i) as Time).is_none());
            assert!(t.depart == 0 || on(t.depart - 1).is_none());
            // In slow motion the same trip takes `slow` times as long.
            let slow = |at: Time| {
                rec.slowed(at, 4.0)
                    .into_iter()
                    .find(|p| p.trip == rec.trip[i])
            };
            let d = rec.duration_ms(i) as Time;
            assert!(slow(t.depart + 4 * d - 8).is_some() && slow(t.depart + 4 * d).is_none());
            let half = slow(t.depart + 2 * d).expect("halfway");
            let real = on(t.depart + d / 2).expect("halfway");
            assert_eq!((half.from, half.to), (real.from, real.to));
        }
    }

    #[test]
    fn walkers_cross_on_the_walk_signal() {
        use lc_movement::signals::{default_signalised, CYCLE_MS};
        use lc_network::{EdgeSpec, Modes};
        // A + junction at node 0: east-west avenue, north-south local.
        let pos = vec![
            [0.0, 0.0],
            [200.0, 0.0],
            [-200.0, 0.0],
            [0.0, 200.0],
            [0.0, -200.0],
        ];
        let mut specs = Vec::new();
        for (arm, speed) in [(1, 13.9), (2, 13.9), (3, 8.3), (4, 8.3)] {
            for (from, to) in [(0, arm), (arm, 0)] {
                specs.push(EdgeSpec {
                    from,
                    to,
                    length_m: 200.0,
                    speed_mps: speed,
                    modes: Modes::CAR | Modes::WALK | Modes::BIKE,
                });
            }
        }
        let g = Graph::from_edges(5, &specs).with_positions(pos);
        let signals = Signals::plan(&g, &default_signalised(&g));
        let plan = *signals.at(0).unwrap();
        let walk = ContractionHierarchy::build(&g, Profile::Walk);
        let bike = ContractionHierarchy::build(&g, Profile::Bike);
        // Walkers heading north and cyclists heading east through the
        // junction, one setting off every second for a cycle.
        let trips: Vec<Trip> = (0..CYCLE_MS as Time / 1000)
            .flat_map(|k| {
                let t = 8 * 3_600_000 + k * 1000;
                [
                    trip(4, 3, t, TravelMode::Walk),
                    trip(2, 1, t, TravelMode::Bike),
                ]
            })
            .collect();
        let rec = RecordedFoot::record(&g, &walk, &bike, &trips, &signals);
        let free = RecordedFoot::record(&g, &walk, &bike, &trips, &Signals::default());
        let mut waited = 0;
        for i in 0..rec.len() {
            let t = &trips[rec.trip[i] as usize];
            let wait = rec.signal_wait_ms(i);
            assert_eq!(rec.duration_ms(i), free.duration_ms(i) + wait);
            assert!(wait < CYCLE_MS);
            assert_eq!(free.signal_wait_ms(i), 0);
            // Reaches the junction after the first arm, leaves it on walk
            // (north-south is phase 1) or on green (east-west, phase 0).
            let arrive = t.depart + free.duration_ms(i) as Time / 2;
            let leave = arrive + wait as Time;
            match t.mode {
                TravelMode::Walk => assert!(plan.walk(1, leave), "walker {i} left on don't walk"),
                _ => assert_eq!(plan.light(0, leave), lc_movement::Light::Green),
            }
            if wait > 0 {
                waited += 1;
                // Standing at the kerb at the end of the first arm.
                let p = rec
                    .at(arrive + wait as Time / 2)
                    .into_iter()
                    .find(|p| p.trip == rec.trip[i])
                    .unwrap();
                assert_eq!((p.to, p.frac), (0, 1.0));
                let p = rec
                    .at(leave + 1)
                    .into_iter()
                    .find(|p| p.trip == rec.trip[i])
                    .unwrap();
                assert_eq!(p.from, 0);
            }
        }
        assert!(waited > rec.len() / 3 && waited < rec.len());
    }
}
