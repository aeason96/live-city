//! Mesoscopic queue-based traffic.
//!
//! Every road link is a first-in first-out queue with three limits:
//!
//! - **free-flow time**: a car cannot leave a link sooner than this after
//!   entering it;
//! - **flow capacity**: at most `capacity_vph` cars per hour leave the link
//!   (intersections, signals and lane counts all show up here);
//! - **storage**: at most `storage` cars fit on the link. A full link blocks
//!   the link feeding it, so jams spill back upstream realistically.
//!
//! This is the same family of model as MATSim's queue simulation. It is far
//! cheaper than per-car physics yet reproduces bottlenecks, spillback and
//! peak-hour delay. Cars stuck at the front of a queue for longer than
//! [`STUCK_MS`] are pushed through to avoid permanent gridlock.

use lc_network::{Graph, Modes};
use std::collections::VecDeque;

pub mod signals;
pub use signals::{Light, Signals};

pub type Time = u64;
pub type LinkId = u32;

/// Simulation step. Matches the sim's fixed tick.
pub const TICK_MS: Time = 1_000;
/// A car blocked at the head of a queue this long is let through.
pub const STUCK_MS: Time = 5 * 60_000;
/// Road space per car in a jam, metres.
pub const CAR_SPACE_M: f32 = 7.5;

/// Physical properties of every link, indexed by global edge index.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Links {
    pub free_ms: Vec<u32>,
    pub capacity_vph: Vec<f32>,
    pub storage: Vec<u32>,
    /// Lanes per link (0 for links cars may not use).
    pub lanes: Vec<u8>,
    /// Traffic signals at the ends of links. Empty: none anywhere.
    pub signals: Signals,
}

impl Links {
    /// Derives capacity and storage from each street's speed class until
    /// streets carry explicit lane counts:
    ///
    /// | Free speed | Lanes | Capacity (veh/h) |
    /// | --- | --- | --- |
    /// | < 40 km/h (local) | 1 | 600 |
    /// | 40-70 km/h (avenue) | 2 | 1,400 |
    /// | > 70 km/h (expressway) | 3 | 5,400 |
    pub fn from_graph(graph: &Graph) -> Links {
        let mut l = Links {
            free_ms: Vec::with_capacity(graph.edge_count()),
            capacity_vph: Vec::with_capacity(graph.edge_count()),
            storage: Vec::with_capacity(graph.edge_count()),
            lanes: Vec::with_capacity(graph.edge_count()),
            signals: Signals::default(),
        };
        for e in graph.edges() {
            let speed_kmh = if e.car_ms > 0 {
                e.length_m as f32 / (e.car_ms as f32 / 1000.0) * 3.6
            } else {
                50.0
            };
            let (lanes, cap) = if !e.modes.contains(Modes::CAR) {
                (0.0, 0.0)
            } else if speed_kmh < 40.0 {
                (1.0, 600.0)
            } else if speed_kmh <= 70.0 {
                (2.0, 1_400.0)
            } else {
                (3.0, 5_400.0)
            };
            l.free_ms.push(e.car_ms);
            l.capacity_vph.push(cap);
            l.lanes.push(lanes as u8);
            l.storage
                .push(((e.length_m as f32 * lanes / CAR_SPACE_M).floor() as u32).max(1));
        }
        l
    }

    /// The same links with traffic signals at the junctions in `signals`.
    pub fn with_signals(mut self, signals: Signals) -> Links {
        self.signals = signals;
        self
    }

    /// The signal a car on `link` must wait for at its end, as
    /// `(plan, phase)`; `None` if the link does not end at a signal.
    fn signal(&self, link: usize) -> Option<(&signals::Plan, u8)> {
        let node = *self.signals.link_node.get(link)?;
        Some((self.signals.at(node)?, self.signals.link_phase[link]))
    }

    /// Time to drive `link` on empty streets, including the mean wait at
    /// its signal for a car arriving at a random moment of the cycle
    /// (red^2 / (2 * cycle), the uniform delay of a fixed-time signal).
    /// A car on the `last` link of its trip parks before the signal.
    pub fn quiet_ms(&self, link: usize, last: bool) -> u32 {
        let wait = match self.signal(link) {
            Some((plan, p)) if !last => {
                let red = (signals::CYCLE_MS - plan.green_ms[p as usize]) as u64;
                (red * red / (2 * signals::CYCLE_MS as u64)) as u32
            }
            _ => 0,
        };
        self.free_ms[link] + wait
    }

    /// Cars per hour that can leave `link` while it may go: its flow
    /// capacity, or on a signalised approach the saturation flow of its
    /// lanes during green.
    fn discharge_vph(&self, link: usize) -> f32 {
        match self.signal(link) {
            Some(_) => (self.lanes[link].max(1) as f32 * signals::SATURATION_VPH_PER_LANE)
                .max(self.capacity_vph[link]),
            None => self.capacity_vph[link],
        }
    }
}

/// A car journey: departure time and the links it drives, in order.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CarJourney {
    pub depart: Time,
    pub links: Vec<LinkId>,
}

/// What happened on the roads today.
#[derive(Clone, Debug)]
pub struct DayResult {
    /// Actual door-to-door driving time per journey (same order as input).
    pub travel_ms: Vec<Time>,
    /// Mean experienced time per link; free-flow time if nobody used it.
    pub link_mean_ms: Vec<u32>,
    /// Cars that left each link during the day.
    pub link_volume: Vec<u32>,
    /// Highest hourly flow out of each link.
    pub link_peak_hour_volume: Vec<u32>,
    /// When each car left each link, if tracing was asked for.
    pub trace: Option<Trace>,
}

/// When every car left every link of its journey: enough to place any car
/// at any moment of the day for display or analysis.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Trace {
    /// `exits[offsets[j] + step]` = time journey `j` left its `step`-th link.
    offsets: Vec<u32>,
    exits: Vec<Time>,
}

impl Trace {
    fn new(journeys: &[CarJourney]) -> Trace {
        let mut offsets = Vec::with_capacity(journeys.len() + 1);
        let mut total = 0u32;
        offsets.push(0);
        for j in journeys {
            total += j.links.len() as u32;
            offsets.push(total);
        }
        Trace {
            offsets,
            exits: vec![0; total as usize],
        }
    }

    /// Exit time from each link of journey `j`, in order.
    pub fn exits(&self, j: usize) -> &[Time] {
        &self.exits[self.offsets[j] as usize..self.offsets[j + 1] as usize]
    }
}

/// Where a car is at time `t`: the link it is on and how far along it,
/// from 0 (just entered) to 1 (at the end, possibly queueing). `None`
/// before departure and after arrival. `exits` comes from [`Trace::exits`].
pub fn car_position(
    links: &Links,
    journey: &CarJourney,
    exits: &[Time],
    t: Time,
) -> Option<(LinkId, f32)> {
    car_progress(links, journey, exits, t).map(|p| (p.link, p.progress.min(1.0)))
}

/// A car at a moment, as [`car_progress`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub link: LinkId,
    /// Index of `link` in the journey.
    pub step: usize,
    /// Time since entering the link over its free-flow time. Above 1 the
    /// car is waiting at the end; the larger, the longer it has waited, so
    /// cars queued at the same link sort front to back by it.
    pub progress: f32,
}

/// Like [`car_position`], with the step and unclamped progress.
pub fn car_progress(
    links: &Links,
    journey: &CarJourney,
    exits: &[Time],
    t: Time,
) -> Option<Progress> {
    let last = *exits.last()?;
    if t < journey.depart || t >= last {
        return None;
    }
    let step = exits.partition_point(|&e| e <= t);
    let entered = if step == 0 {
        journey.depart
    } else {
        exits[step - 1]
    };
    let link = journey.links[step];
    let free = links.free_ms[link as usize].max(1) as f32;
    Some(Progress {
        link,
        step,
        progress: (t - entered) as f32 / free,
    })
}

#[derive(Clone, Copy)]
struct Car {
    journey: u32,
    step: u32,
    entered: Time,
    ready: Time,
}

/// Simulates one day of car journeys through the queue network.
pub fn simulate_day(links: &Links, journeys: &[CarJourney]) -> DayResult {
    simulate_day_traced(links, journeys, false)
}

/// Like [`simulate_day`], and with `trace` also records when every car left
/// every link (see [`DayResult::trace`]).
pub fn simulate_day_traced(links: &Links, journeys: &[CarJourney], trace: bool) -> DayResult {
    let mut tracer = trace.then(|| Trace::new(journeys));
    let n_links = links.free_ms.len();
    let mut queues: Vec<VecDeque<Car>> = vec![VecDeque::new(); n_links];
    let mut occupancy = vec![0u32; n_links];
    // Idle links hold a full unit of credit so a lone car is not delayed.
    let mut credit = vec![1f32; n_links];
    let mut active = vec![false; n_links];
    let mut active_list: Vec<LinkId> = Vec::new();

    let mut time_sum = vec![0u64; n_links];
    let mut volume = vec![0u32; n_links];
    let mut hour_volume = vec![[0u32; 48]; 0];
    hour_volume.resize(n_links, [0u32; 48]);
    let mut travel_ms = vec![0; journeys.len()];

    let mut order: Vec<u32> = (0..journeys.len() as u32)
        .filter(|&j| !journeys[j as usize].links.is_empty())
        .collect();
    order.sort_by_key(|&j| (journeys[j as usize].depart, j));
    let mut next = 0;
    let mut remaining = order.len();
    let Some(&first) = order.first() else {
        return DayResult {
            travel_ms,
            link_mean_ms: links.free_ms.clone(),
            link_volume: volume,
            link_peak_hour_volume: vec![0; n_links],
            trace: tracer,
        };
    };
    let mut now = journeys[first as usize].depart / TICK_MS * TICK_MS;

    let enter = |link: LinkId,
                 car: Car,
                 queues: &mut Vec<VecDeque<Car>>,
                 occupancy: &mut Vec<u32>,
                 active: &mut Vec<bool>,
                 active_list: &mut Vec<LinkId>| {
        let l = link as usize;
        queues[l].push_back(car);
        occupancy[l] += 1;
        if !active[l] {
            active[l] = true;
            active_list.push(link);
        }
    };

    while remaining > 0 {
        // New departures enter their first link (from a garage or kerb, so
        // they do not wait for storage).
        while next < order.len() && journeys[order[next] as usize].depart <= now {
            let j = order[next];
            let l = journeys[j as usize].links[0];
            enter(
                l,
                Car {
                    journey: j,
                    step: 0,
                    entered: journeys[j as usize].depart,
                    ready: journeys[j as usize].depart + links.free_ms[l as usize] as Time,
                },
                &mut queues,
                &mut occupancy,
                &mut active,
                &mut active_list,
            );
            next += 1;
        }

        active_list.sort_unstable();
        let mut i = 0;
        while i < active_list.len() {
            let l = active_list[i] as usize;
            let per_tick = links.discharge_vph(l).max(60.0) / 3600.0 * (TICK_MS as f32 / 1000.0);
            credit[l] = (credit[l] + per_tick).min(per_tick.max(1.0));
            let signal = links.signal(l);
            while credit[l] >= 1.0 {
                let Some(&car) = queues[l].front() else {
                    break;
                };
                if car.ready > now {
                    break;
                }
                let route = &journeys[car.journey as usize].links;
                let last = car.step as usize + 1 == route.len();
                // A car that ends its trip on this link parks before the
                // junction; everyone else waits for green.
                let held = |t: Time| {
                    !last && signal.is_some_and(|(plan, p)| plan.light(p, t) != Light::Green)
                };
                if held(now) {
                    break;
                }
                if !last {
                    let nl = route[car.step as usize + 1] as usize;
                    let stuck = now - car.ready >= STUCK_MS;
                    if occupancy[nl] >= links.storage[nl] && !stuck {
                        break; // Spillback: downstream is full.
                    }
                }
                // A car that became ready during this tick leaves at its exact
                // ready time, so the tick length adds no artificial delay.
                let exit = if car.ready + TICK_MS > now && !held(car.ready) {
                    car.ready
                } else {
                    now
                };
                queues[l].pop_front();
                occupancy[l] -= 1;
                credit[l] -= 1.0;
                time_sum[l] += exit - car.entered;
                volume[l] += 1;
                if let Some(tr) = tracer.as_mut() {
                    tr.exits[(tr.offsets[car.journey as usize] + car.step) as usize] = exit;
                }
                hour_volume[l][((now / 3_600_000) as usize).min(47)] += 1;
                if last {
                    let j = car.journey as usize;
                    travel_ms[j] = exit - journeys[j].depart;
                    remaining -= 1;
                } else {
                    let nl = route[car.step as usize + 1];
                    enter(
                        nl,
                        Car {
                            journey: car.journey,
                            step: car.step + 1,
                            entered: exit,
                            ready: exit + links.free_ms[nl as usize] as Time,
                        },
                        &mut queues,
                        &mut occupancy,
                        &mut active,
                        &mut active_list,
                    );
                }
            }
            i += 1;
        }
        active_list.retain(|&l| {
            let keep = !queues[l as usize].is_empty();
            if !keep {
                active[l as usize] = false;
                credit[l as usize] = credit[l as usize].max(1.0);
            }
            keep
        });
        now += TICK_MS;
    }

    let link_mean_ms = (0..n_links)
        .map(|l| {
            if volume[l] == 0 {
                links.free_ms[l]
            } else {
                (time_sum[l] / volume[l] as u64) as u32
            }
        })
        .collect();
    DayResult {
        travel_ms,
        link_mean_ms,
        link_volume: volume,
        link_peak_hour_volume: hour_volume
            .iter()
            .map(|h| *h.iter().max().unwrap())
            .collect(),
        trace: tracer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::{EdgeSpec, Profile};

    /// A chain 0 -> 1 -> 2 of 500 m local streets (600 veh/h each).
    fn chain() -> (Graph, Links) {
        let e = |from, to| EdgeSpec {
            from,
            to,
            length_m: 500.0,
            speed_mps: 8.3,
            modes: Modes::CAR,
        };
        let g = Graph::from_edges(3, &[e(0, 1), e(1, 2)]);
        let links = Links::from_graph(&g);
        (g, links)
    }

    fn journey(g: &Graph, depart: Time) -> CarJourney {
        CarJourney {
            depart,
            links: vec![
                g.find_edge(0, 1, Profile::Car, None).unwrap() as LinkId,
                g.find_edge(1, 2, Profile::Car, None).unwrap() as LinkId,
            ],
        }
    }

    #[test]
    fn lone_car_drives_at_free_flow() {
        let (g, links) = chain();
        let r = simulate_day(&links, &[journey(&g, 8 * 3_600_000)]);
        let free = (links.free_ms[0] + links.free_ms[1]) as Time;
        // Within one tick per link of free flow.
        assert!(
            r.travel_ms[0] >= free && r.travel_ms[0] <= free + 2 * TICK_MS,
            "{r:?}"
        );
    }

    #[test]
    fn trace_places_cars_consistently() {
        let (g, links) = chain();
        let js: Vec<_> = (0..300)
            .map(|i| journey(&g, 8 * 3_600_000 + i * 1_000))
            .collect();
        let plain = simulate_day(&links, &js);
        let r = simulate_day_traced(&links, &js, true);
        assert!(plain.trace.is_none());
        // Tracing must not change the outcome.
        assert_eq!(plain.travel_ms, r.travel_ms);
        let trace = r.trace.unwrap();
        for (j, journey) in js.iter().enumerate() {
            let exits = trace.exits(j);
            assert_eq!(exits.len(), 2);
            assert!(exits[0] >= journey.depart && exits[0] <= exits[1]);
            assert_eq!(exits[1] - journey.depart, r.travel_ms[j]);
            assert_eq!(
                car_position(&links, journey, exits, journey.depart - 1),
                None
            );
            assert_eq!(car_position(&links, journey, exits, exits[1]), None);
            // Progress never goes backwards along the journey.
            let mut last = (0usize, 0f32);
            let mut t = journey.depart;
            while t < exits[1] {
                let (link, frac) = car_position(&links, journey, exits, t).unwrap();
                let step = journey.links.iter().position(|&l| l == link).unwrap();
                assert!((0.0..=1.0).contains(&frac));
                assert!((step, frac) >= last, "car {j} went backwards at {t}");
                last = (step, frac);
                t += 5_000;
            }
        }
    }

    #[test]
    fn capacity_limits_throughput() {
        let (g, links) = chain();
        // 600 cars all leaving at 08:00 on a 600 veh/h street.
        let js: Vec<_> = (0..600).map(|_| journey(&g, 8 * 3_600_000)).collect();
        let r = simulate_day(&links, &js);
        let last = *r.travel_ms.iter().max().unwrap();
        // The last car needs about an hour to get through.
        assert!(
            (55 * 60_000..70 * 60_000).contains(&last),
            "last car {last} ms"
        );
        assert_eq!(r.link_volume[0], 600);
        assert!(r.link_peak_hour_volume[0] <= 610);
    }

    #[test]
    fn spillback_blocks_upstream() {
        // A long fast feeder into a short local street.
        let feeder = EdgeSpec {
            from: 0,
            to: 1,
            length_m: 2000.0,
            speed_mps: 27.8,
            modes: Modes::CAR,
        };
        let neck = EdgeSpec {
            from: 1,
            to: 2,
            length_m: 75.0,
            speed_mps: 8.3,
            modes: Modes::CAR,
        };
        let g = Graph::from_edges(3, &[feeder, neck]);
        let links = Links::from_graph(&g);
        assert_eq!(links.storage[1], 10);
        let js: Vec<_> = (0..300)
            .map(|i| CarJourney {
                depart: 8 * 3_600_000 + i * 2_000,
                links: vec![0, 1],
            })
            .collect();
        let r = simulate_day(&links, &js);
        // The feeder's experienced time far exceeds its free-flow time.
        assert!(
            r.link_mean_ms[0] > 3 * links.free_ms[0],
            "{:?}",
            r.link_mean_ms
        );
    }

    /// The + junction of `signals::tests::cross` with its default signal.
    fn signalled_cross() -> (Graph, Links) {
        let g = signals::tests::cross();
        let s = Signals::plan(&g, &signals::default_signalised(&g));
        let links = Links::from_graph(&g).with_signals(s);
        (g, links)
    }

    fn through(g: &Graph, a: u32, b: u32, depart: Time) -> CarJourney {
        let e = |u, v| g.find_edge(u, v, Profile::Car, None).unwrap() as LinkId;
        CarJourney {
            depart,
            links: vec![e(a, 0), e(0, b)],
        }
    }

    #[test]
    fn lone_cars_wait_out_the_red() {
        let (g, links) = signalled_cross();
        let plain = Links::from_graph(&g);
        let plan = *links.signals.at(0).unwrap();
        // One car at a time from the side street, at every second of a
        // cycle: delay averages red^2 / (2 * cycle), as at a real signal.
        let (mut sum, mut worst) = (0u64, 0u64);
        for k in 0..60 {
            let j = [through(&g, 3, 4, 8 * 3_600_000 + k * 1_000)];
            let free = simulate_day(&plain, &j).travel_ms[0];
            let r = simulate_day(&links, &j).travel_ms[0];
            assert!(r >= free);
            sum += r - free;
            worst = worst.max(r - free);
        }
        let red = (signals::CYCLE_MS - plan.green_ms[1]) as f64 / 1000.0;
        let expected = red * red / (2.0 * signals::CYCLE_MS as f64 / 1000.0);
        let mean = sum as f64 / 60.0 / 1000.0;
        assert!(
            (mean - expected).abs() < 3.0,
            "mean delay {mean:.1} s, expected {expected:.1} s"
        );
        assert!(worst as f64 / 1000.0 <= red + 2.0, "worst {worst}");
        // The quiet time of the trip is the free time plus that mean wait.
        let j = through(&g, 3, 4, 8 * 3_600_000);
        let n = j.links.len();
        let quiet: u32 = (0..n)
            .map(|i| links.quiet_ms(j.links[i] as usize, i + 1 == n))
            .sum();
        let free = simulate_day(&plain, &[j]).travel_ms[0] as f64;
        let quiet_wait = (quiet as f64 - free) / 1000.0;
        assert!(
            (quiet_wait - mean).abs() < 3.0,
            "quiet wait {quiet_wait:.1} s, mean delay {mean:.1} s"
        );
        // Cars that end their trip on the approach never wait.
        let e = g.find_edge(3, 0, Profile::Car, None).unwrap() as LinkId;
        for k in 0..60 {
            let j = [CarJourney {
                depart: 8 * 3_600_000 + k * 1_000,
                links: vec![e],
            }];
            assert_eq!(
                simulate_day(&links, &j).travel_ms,
                simulate_day(&plain, &j).travel_ms
            );
        }
    }

    #[test]
    fn signals_split_capacity_by_green_time() {
        let (g, mut links) = signalled_cross();
        let plan = *links.signals.at(0).unwrap();
        // Leaving the junction is never the bottleneck here.
        for b in [2, 4] {
            links.capacity_vph[g.find_edge(0, b, Profile::Car, None).unwrap()] = 10_000.0;
        }
        // 2,500 cars queue on each street at once.
        let mut js = Vec::new();
        for _ in 0..2500 {
            js.push(through(&g, 3, 4, 8 * 3_600_000));
            js.push(through(&g, 1, 2, 8 * 3_600_000));
        }
        let r = simulate_day_traced(&links, &js, true);
        let trace = r.trace.unwrap();
        let in_first_hour = |step: usize| {
            (0..js.len())
                .filter(|&j| j % 2 == step)
                .filter(|&j| trace.exits(j)[0] < 9 * 3_600_000)
                .count() as f64
        };
        // Side street: 1 lane at 1,800/h for 20 s of each minute = 600/h.
        // Avenue: 2 lanes for 32 s = 1,920/h.
        for (step, lanes, p) in [(0, 1.0, 1), (1, 2.0, 0)] {
            let expected = lanes * 1800.0 * plan.green_ms[p] as f64 / signals::CYCLE_MS as f64;
            let got = in_first_hour(step);
            assert!(
                (got - expected).abs() < 0.08 * expected,
                "phase {p}: {got} cars in the first hour, expected {expected}"
            );
        }
        // Nobody crosses on red.
        for (j, journey) in js.iter().enumerate() {
            let exit = trace.exits(j)[0];
            assert_eq!(
                links.signals.link_light(journey.links[0] as usize, exit),
                Some(Light::Green),
                "car {j} left at {exit}"
            );
        }
    }

    #[test]
    fn deterministic() {
        let (g, links) = chain();
        let js: Vec<_> = (0..200)
            .map(|i| journey(&g, 7 * 3_600_000 + i * 7_000))
            .collect();
        let a = simulate_day(&links, &js);
        let b = simulate_day(&links, &js);
        assert_eq!(a.travel_ms, b.travel_ms);
    }
}
