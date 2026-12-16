//! People walking and cycling through the day, for a viewer to show.
//!
//! Walking and cycling do not congest in this model, so a person's
//! position follows from the route and the free-flow time of each edge.
//! Routes are flattened into a few shared `Vec`s (one entry per node), so
//! recording a day allocates nothing per trip.

use lc_agents::{TravelMode, Trip};
use lc_movement::Time;
use lc_network::{ChQuery, ContractionHierarchy, Graph, NodeId, Profile};

/// How a recorded person travels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FootMode {
    Walk,
    Bike,
}

/// Every walking and cycling trip of a day with its route and timing.
#[derive(Clone, Debug, Default)]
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
    pub fn record(
        graph: &Graph,
        walk: &ContractionHierarchy,
        bike: &ContractionHierarchy,
        trips: &[Trip],
    ) -> RecordedFoot {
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
            out.nodes.push(route.nodes[0]);
            out.at_ms.push(0);
            for w in route.nodes.windows(2) {
                let e = graph
                    .find_edge(w[0], w[1], profile, None)
                    .expect("route edge exists");
                elapsed += graph.edge(e).travel_ms(profile).expect("usable edge");
                out.nodes.push(w[1]);
                out.at_ms.push(elapsed);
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

    /// Door-to-door time of recorded trip `i`, ms.
    pub fn duration_ms(&self, i: usize) -> u32 {
        self.at_ms[self.start[i + 1] as usize - 1]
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
            // edge that ends there.
            let k = times.partition_point(|&m| m as Time <= into);
            let (t0, t1) = (times[k - 1] as Time, times[k] as Time);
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
        let rec = RecordedFoot::record(&g, &walk, &bike, &trips);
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
}
