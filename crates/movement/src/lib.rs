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

pub type Time = u64;
pub type LinkId = u32;

/// Simulation step. Matches the sim's fixed tick.
pub const TICK_MS: Time = 1_000;
/// A car blocked at the head of a queue this long is let through.
pub const STUCK_MS: Time = 5 * 60_000;
/// Road space per car in a jam, metres.
pub const CAR_SPACE_M: f32 = 7.5;

/// Physical properties of every link, indexed by global edge index.
#[derive(Clone, Debug)]
pub struct Links {
    pub free_ms: Vec<u32>,
    pub capacity_vph: Vec<f32>,
    pub storage: Vec<u32>,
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
            l.storage
                .push(((e.length_m as f32 * lanes / CAR_SPACE_M).floor() as u32).max(1));
        }
        l
    }
}

/// A car journey: departure time and the links it drives, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, Default)]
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
    Some((link, ((t - entered) as f32 / free).min(1.0)))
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
            let per_tick = links.capacity_vph[l].max(60.0) / 3600.0 * (TICK_MS as f32 / 1000.0);
            credit[l] = (credit[l] + per_tick).min(per_tick.max(1.0));
            while credit[l] >= 1.0 {
                let Some(&car) = queues[l].front() else {
                    break;
                };
                if car.ready > now {
                    break;
                }
                let route = &journeys[car.journey as usize].links;
                let last = car.step as usize + 1 == route.len();
                if !last {
                    let nl = route[car.step as usize + 1] as usize;
                    let stuck = now - car.ready >= STUCK_MS;
                    if occupancy[nl] >= links.storage[nl] && !stuck {
                        break; // Spillback: downstream is full.
                    }
                }
                // A car that became ready during this tick leaves at its exact
                // ready time, so the tick length adds no artificial delay.
                let exit = if car.ready + TICK_MS > now {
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
