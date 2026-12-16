//! Traffic signals at intersections.
//!
//! A signalised junction runs a fixed two-phase plan. Every approach (a
//! car link ending at the junction) belongs to one phase by its direction:
//! phase 0 is the axis of the fastest street through the junction, phase 1
//! the cross street. Each cycle runs phase 0 green, amber, a moment of
//! all-red, then phase 1 green, amber and all-red again.
//!
//! - Cars leave an approach only on green, at saturation flow (one car per
//!   2 s per lane), so a red light both holds single cars and splits the
//!   junction's capacity between the two directions.
//! - People on foot may start to cross on the walk signal of the phase they
//!   walk along: the first part of that phase's green, before the flashing
//!   "don't walk". Cyclists ride with the traffic and wait for green.
//!
//! Which junctions get signals by default ([`default_signalised`]): every
//! junction of three or more streets where an avenue (40 to 70 km/h) meets
//! another street. Junctions of local streets only stay sign-controlled
//! with no fixed stop, and expressways run free. The player can switch any
//! junction on or off.

use lc_network::{Graph, Modes, NodeId};

use crate::Time;

/// Length of every signal cycle.
pub const CYCLE_MS: u32 = 60_000;
/// Amber after each green.
pub const AMBER_MS: u32 = 3_000;
/// All directions red after each amber, to clear the junction.
pub const ALL_RED_MS: u32 = 1_000;
/// The walk signal ends this long before green does (flashing "don't
/// walk"), so nobody starts to cross who cannot finish.
pub const DONT_WALK_MS: u32 = 6_000;
/// Cars per hour of green per lane leaving a signalised approach.
pub const SATURATION_VPH_PER_LANE: f32 = 1_800.0;
/// Green time of the main street where an avenue crosses a smaller street.
pub const MAIN_GREEN_MS: u32 = 32_000;
/// No signal on this link.
pub const NO_SIGNAL: u32 = u32::MAX;

/// What a signal head shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Green,
    Amber,
    Red,
}

/// The fixed-time plan of one signalised junction.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Plan {
    /// Unit direction of phase 0's street axis (either way along it).
    pub axis: [f32; 2],
    /// Where in its cycle the junction is at midnight, ms.
    pub offset_ms: u32,
    /// Green time of phase 0 and phase 1, ms.
    pub green_ms: [u32; 2],
}

impl Plan {
    fn pos(&self, t: Time) -> u32 {
        ((t + self.offset_ms as Time) % CYCLE_MS as Time) as u32
    }

    /// When phase `p`'s green starts within the cycle.
    fn start(&self, p: u8) -> u32 {
        if p == 0 {
            0
        } else {
            self.green_ms[0] + AMBER_MS + ALL_RED_MS
        }
    }

    /// The light phase `p` shows at time `t`.
    pub fn light(&self, p: u8, t: Time) -> Light {
        let into = (self.pos(t) + CYCLE_MS - self.start(p)) % CYCLE_MS;
        let g = self.green_ms[p as usize];
        if into < g {
            Light::Green
        } else if into < g + AMBER_MS {
            Light::Amber
        } else {
            Light::Red
        }
    }

    /// Whether people walking along phase `p` may start to cross at `t`.
    pub fn walk(&self, p: u8, t: Time) -> bool {
        let into = (self.pos(t) + CYCLE_MS - self.start(p)) % CYCLE_MS;
        into < self.green_ms[p as usize].saturating_sub(DONT_WALK_MS)
    }

    /// How long someone arriving at `t` waits for phase `p`'s green (or,
    /// with `walk`, its walk signal). 0 if it is showing now.
    pub fn wait_ms(&self, p: u8, t: Time, walk: bool) -> u32 {
        let into = (self.pos(t) + CYCLE_MS - self.start(p)) % CYCLE_MS;
        let open = if walk {
            self.green_ms[p as usize].saturating_sub(DONT_WALK_MS)
        } else {
            self.green_ms[p as usize]
        };
        if into < open {
            0
        } else {
            CYCLE_MS - into
        }
    }

    /// The phase that traffic heading in direction `dir` (any length)
    /// belongs to.
    pub fn phase_of(&self, dir: [f32; 2]) -> u8 {
        let len = dir[0].hypot(dir[1]).max(1e-6);
        let along = (dir[0] * self.axis[0] + dir[1] * self.axis[1]).abs() / len;
        // Within 45 degrees of the axis.
        if along >= std::f32::consts::FRAC_1_SQRT_2 {
            0
        } else {
            1
        }
    }
}

/// Every junction's signal plan and every link's approach.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Signals {
    /// Plan per node; `None` where there is no signal.
    pub plans: Vec<Option<Plan>>,
    /// Per link: the signalised node it ends at, or [`NO_SIGNAL`].
    pub link_node: Vec<NodeId>,
    /// Per link: its phase at that node.
    pub link_phase: Vec<u8>,
}

fn speed_kmh(e: &lc_network::Edge) -> f32 {
    if e.car_ms > 0 {
        e.length_m as f32 / (e.car_ms as f32 / 1000.0) * 3.6
    } else {
        50.0
    }
}

/// Speed class of a street: 0 local, 1 avenue, 2 expressway.
fn class(e: &lc_network::Edge) -> u8 {
    let v = speed_kmh(e);
    if v < 40.0 {
        0
    } else if v <= 70.0 {
        1
    } else {
        2
    }
}

/// Start node of every edge.
fn edge_from(graph: &Graph) -> Vec<NodeId> {
    let mut from = vec![0; graph.edge_count()];
    for u in 0..graph.node_count() as NodeId {
        for i in graph.edge_range(u) {
            from[i] = u;
        }
    }
    from
}

/// Car links arriving at each node, as edge indices.
fn approaches(graph: &Graph) -> Vec<Vec<u32>> {
    let mut into = vec![Vec::new(); graph.node_count()];
    for (i, e) in graph.edges().iter().enumerate() {
        if e.modes.contains(Modes::CAR) {
            into[e.to as usize].push(i as u32);
        }
    }
    into
}

/// The junctions that get signals unless the player says otherwise: three
/// or more streets meeting where at least one is an avenue. All `false` if
/// the graph has no node positions (directions are unknown).
pub fn default_signalised(graph: &Graph) -> Vec<bool> {
    let n = graph.node_count();
    if graph.positions().len() != n {
        return vec![false; n];
    }
    approaches(graph)
        .iter()
        .map(|into| into.len() >= 3 && into.iter().any(|&i| class(graph.edge(i as usize)) == 1))
        .collect()
}

impl Signals {
    /// No signals anywhere.
    pub fn none(graph: &Graph) -> Signals {
        Signals {
            plans: vec![None; graph.node_count()],
            link_node: vec![NO_SIGNAL; graph.edge_count()],
            link_phase: vec![0; graph.edge_count()],
        }
    }

    /// Signal plans for the junctions marked in `signalised`. A marked node
    /// with fewer than three car approaches, or whose approaches all run
    /// along one axis, gets no signal: there is nothing to separate.
    /// Offsets are spread over the cycle by node id, so neighbouring
    /// junctions do not all turn green together.
    pub fn plan(graph: &Graph, signalised: &[bool]) -> Signals {
        let mut s = Signals::none(graph);
        let pos = graph.positions();
        if pos.len() != graph.node_count() {
            return s;
        }
        let from = edge_from(graph);
        for (node, into) in approaches(graph).iter().enumerate() {
            if !signalised.get(node).copied().unwrap_or(false) || into.len() < 3 {
                continue;
            }
            let dir = |i: u32| {
                let a = pos[from[i as usize] as usize];
                let b = pos[node];
                [b[0] - a[0], b[1] - a[1]]
            };
            // The main axis follows the fastest approach (lowest edge
            // index on ties, for determinism).
            let main = *into
                .iter()
                .max_by(|&&a, &&b| {
                    speed_kmh(graph.edge(a as usize))
                        .total_cmp(&speed_kmh(graph.edge(b as usize)))
                        .then(b.cmp(&a))
                })
                .expect("three approaches");
            let d = dir(main);
            let len = d[0].hypot(d[1]);
            if len <= 0.0 {
                continue;
            }
            let mut plan = Plan {
                axis: [d[0] / len, d[1] / len],
                offset_ms: 0,
                green_ms: [0, 0],
            };
            let mut top = [None::<u8>; 2];
            for &i in into {
                let p = plan.phase_of(dir(i)) as usize;
                let c = class(graph.edge(i as usize));
                top[p] = Some(top[p].map_or(c, |t| t.max(c)));
            }
            let (Some(c0), Some(c1)) = (top[0], top[1]) else {
                continue;
            };
            let green = CYCLE_MS - 2 * (AMBER_MS + ALL_RED_MS);
            let g0 = if c0 > c1 { MAIN_GREEN_MS } else { green / 2 };
            plan.green_ms = [g0, green - g0];
            plan.offset_ms = (mix(node as u64) % (CYCLE_MS / 1000) as u64) as u32 * 1000;
            for &i in into {
                s.link_node[i as usize] = node as NodeId;
                s.link_phase[i as usize] = plan.phase_of(dir(i));
            }
            s.plans[node] = Some(plan);
        }
        s
    }

    /// Default signals with the player's choices applied:
    /// `overrides` lists `(node, on)` pairs.
    pub fn with_overrides(graph: &Graph, overrides: &[(NodeId, bool)]) -> Signals {
        let mut on = default_signalised(graph);
        if on.len() == graph.node_count() && graph.positions().len() == graph.node_count() {
            for &(n, v) in overrides {
                if let Some(slot) = on.get_mut(n as usize) {
                    *slot = v;
                }
            }
        }
        Signals::plan(graph, &on)
    }

    pub fn is_empty(&self) -> bool {
        self.plans.iter().all(Option::is_none)
    }

    /// Signalised junctions.
    pub fn count(&self) -> usize {
        self.plans.iter().filter(|p| p.is_some()).count()
    }

    /// The plan at `node`, if it has a signal.
    pub fn at(&self, node: NodeId) -> Option<&Plan> {
        self.plans.get(node as usize)?.as_ref()
    }

    /// The light facing link `link` at `t`, if it ends at a signal.
    pub fn link_light(&self, link: usize, t: Time) -> Option<Light> {
        let node = *self.link_node.get(link)?;
        let plan = self.at(node)?;
        Some(plan.light(self.link_phase[link], t))
    }
}

/// SplitMix64 finaliser: a fixed scramble of node ids into offsets.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lc_network::EdgeSpec;

    /// A + junction at node 0 with an east-west avenue and a north-south
    /// local street, 200 m arms.
    pub(crate) fn cross() -> Graph {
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
        Graph::from_edges(5, &specs).with_positions(pos)
    }

    #[test]
    fn avenue_junction_gets_two_phases() {
        let g = cross();
        let on = default_signalised(&g);
        assert_eq!(on, vec![true, false, false, false, false]);
        let s = Signals::plan(&g, &on);
        assert_eq!(s.count(), 1);
        let plan = s.at(0).unwrap();
        // The avenue gets the longer green.
        assert_eq!(
            plan.green_ms,
            [MAIN_GREEN_MS, CYCLE_MS - 8_000 - MAIN_GREEN_MS]
        );
        let ew = g.find_edge(1, 0, lc_network::Profile::Car, None).unwrap();
        let ns = g.find_edge(3, 0, lc_network::Profile::Car, None).unwrap();
        assert_eq!((s.link_phase[ew], s.link_phase[ns]), (0, 1));
        assert_eq!(s.link_node[ew], 0);
        let out = g.find_edge(0, 1, lc_network::Profile::Car, None).unwrap();
        assert_eq!(s.link_node[out], NO_SIGNAL);
    }

    #[test]
    fn conflicting_phases_are_never_green_together() {
        let g = cross();
        let s = Signals::plan(&g, &default_signalised(&g));
        let plan = s.at(0).unwrap();
        let (mut green, mut walk) = ([0u32; 2], [0u32; 2]);
        for t in (0..CYCLE_MS as Time * 3).step_by(250) {
            let (a, b) = (plan.light(0, t), plan.light(1, t));
            assert!(a == Light::Red || b == Light::Red, "both open at {t}");
            for p in 0..2u8 {
                if plan.light(p, t) == Light::Green {
                    green[p as usize] += 250;
                }
                if plan.walk(p, t) {
                    walk[p as usize] += 250;
                    assert_eq!(plan.light(p, t), Light::Green, "walk only on green");
                    assert_eq!(plan.light(1 - p, t), Light::Red);
                }
                // Waiting lands exactly on the next green.
                let w = plan.wait_ms(p, t, false) as Time;
                assert_eq!(plan.light(p, t + w), Light::Green);
                assert!(w == 0 || plan.light(p, t + w - 1) != Light::Green);
                let w = plan.wait_ms(p, t, true) as Time;
                assert!(plan.walk(p, t + w));
            }
        }
        assert_eq!(green, [3 * plan.green_ms[0], 3 * plan.green_ms[1]]);
        assert!(walk[0] < green[0] && walk[1] < green[1]);
    }

    #[test]
    fn overrides_switch_junctions() {
        let g = cross();
        assert_eq!(Signals::with_overrides(&g, &[(0, false)]).count(), 0);
        assert_eq!(Signals::with_overrides(&g, &[]).count(), 1);
        // A dead end cannot hold a signal even if asked.
        assert_eq!(
            Signals::with_overrides(&g, &[(0, false), (1, true)]).count(),
            0
        );
        // No positions, no signals.
        let bare = Graph::from_edges(2, &[]);
        assert!(Signals::with_overrides(&bare, &[(0, true)]).is_empty());
    }
}
