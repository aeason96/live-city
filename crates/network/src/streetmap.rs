//! An editable street map: the player draws roads, the map keeps a clean
//! planar network.
//!
//! Drawing a road from one point to another:
//!
//! - snaps each end to an existing node within [`SNAP_M`], else to the
//!   nearest point on an existing street within [`SNAP_M`] (splitting that
//!   street, a T-junction), else makes a new node;
//! - splits the new road and every street it crosses at each crossing, so
//!   crossings are always junctions;
//! - cuts long pieces into blocks of at most [`MAX_BLOCK_M`], so every
//!   stretch of road has nodes that buildings can face.
//!
//! Nodes are only ever added, never removed or renumbered, so anything
//! indexed by node (parcels, homes, stops) stays valid as the map changes.
//! Streets are rebuilt freely; per-edge data must be rebuilt with them.

use crate::{Edge, EdgeSpec, Graph, Modes, NodeId};

/// Ends closer than this to a node or street join it, metres.
pub const SNAP_M: f32 = 15.0;
/// Longest street segment between two nodes, metres.
pub const MAX_BLOCK_M: f32 = 100.0;
/// A crossing this close to an existing node joins that node, metres.
pub const JOIN_M: f32 = 2.0;
/// A point this near a node is at that node (see [`StreetMap::node_on_street`]).
pub const ON_NODE_M: f32 = 0.5;
/// Shortest street segment the map will create, metres.
pub const MIN_SEGMENT_M: f32 = 1.0;

/// What a street is built as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum StreetKind {
    /// Gone: nobody can use it.
    Removed,
    /// Walking and cycling only: a wide paved trail with trees, like a
    /// greenway or a promenade. No building faces it: lots front the
    /// streets either side and back onto it.
    CarFree,
    /// A narrow lane between buildings, about 4 m wall to wall, for
    /// walking and slow cycling only: a Tokyo yokocho or a medieval
    /// lane. Lots along it are narrow, so it fills with small shops,
    /// bars and eateries.
    Alley,
    /// 30 km/h, one lane each way, open to all.
    Local,
    /// 50 km/h, two lanes each way, open to all.
    Avenue,
    /// 100 km/h, three lanes each way, cars only.
    Expressway,
}

impl StreetKind {
    pub fn modes(self) -> Modes {
        let walk_bike = Modes::WALK | Modes::BIKE;
        match self {
            StreetKind::Removed => Modes::empty(),
            StreetKind::CarFree | StreetKind::Alley => walk_bike,
            StreetKind::Local | StreetKind::Avenue => walk_bike | Modes::CAR,
            StreetKind::Expressway => Modes::CAR,
        }
    }

    pub fn speed_mps(self) -> f32 {
        match self {
            StreetKind::Removed | StreetKind::CarFree | StreetKind::Local => 8.3,
            // Cyclists weave between people and doorways at a jog.
            StreetKind::Alley => ALLEY_SPEED_MPS,
            StreetKind::Avenue => 13.9,
            StreetKind::Expressway => 27.8,
        }
    }

    /// What a network edge is, read from its modes and speed: the inverse
    /// of [`StreetKind::modes`] and [`StreetKind::speed_mps`].
    pub fn of_edge(e: &Edge) -> StreetKind {
        if e.modes == Modes::empty() {
            StreetKind::Removed
        } else if !e.modes.contains(Modes::CAR) {
            // Slower than 5 m/s: an alley.
            if (e.car_ms as u64) * 5 > (e.length_m as u64) * 1000 {
                StreetKind::Alley
            } else {
                StreetKind::CarFree
            }
        } else if !e.modes.contains(Modes::WALK) {
            StreetKind::Expressway
        } else if (e.car_ms as u64) * 10 < (e.length_m as u64) * 1000 {
            // Faster than 10 m/s: an avenue.
            StreetKind::Avenue
        } else {
            StreetKind::Local
        }
    }

    /// Width of the paved roadway between the kerbs, metres (the viewer
    /// draws streets this wide: `CARRIAGEWAY_M` in viewer/src/roads.ts).
    pub fn carriageway_m(self) -> f32 {
        match self {
            StreetKind::Removed => 0.0,
            StreetKind::CarFree => 6.0,
            StreetKind::Alley => 4.0,
            StreetKind::Local => 8.0,
            StreetKind::Avenue => 14.0,
            StreetKind::Expressway => 19.0,
        }
    }

    /// From the centre line to where buildings may start: half the paved
    /// width plus the sidewalk (or verge), metres.
    pub fn setback_m(self) -> f32 {
        match self {
            StreetKind::Removed => 0.0,
            StreetKind::CarFree => 3.0,
            // Shopfronts open straight onto the paving.
            StreetKind::Alley => 2.0,
            StreetKind::Local => 6.5,
            StreetKind::Avenue => 10.5,
            StreetKind::Expressway => 11.0,
        }
    }

    /// Can buildings face it? Not an expressway (no sidewalk, no door)
    /// and not a car-free street, which is a trail through the blocks: a
    /// lane lined with doors is an alley.
    pub fn has_frontage(self) -> bool {
        matches!(
            self,
            StreetKind::Alley | StreetKind::Local | StreetKind::Avenue
        )
    }

    /// Preferred width of the lots facing it, metres, where it differs
    /// from the usual: small shopfronts along an alley.
    pub fn lot_frontage_m(self) -> Option<f32> {
        match self {
            StreetKind::Alley => Some(ALLEY_LOT_FRONTAGE_M),
            _ => None,
        }
    }
}

/// How fast a bike can go along an alley, metres per second (about
/// 11 km/h). Walkers are slower than this anyway.
pub const ALLEY_SPEED_MPS: f32 = 3.0;
/// Width of a typical lot along an alley: a small bar or shop.
pub const ALLEY_LOT_FRONTAGE_M: f32 = 7.0;

/// A two-way street between two nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Street {
    pub a: NodeId,
    pub b: NodeId,
    pub kind: StreetKind,
}

/// Nodes with positions in metres, and the streets joining them.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StreetMap {
    pub nodes: Vec<[f32; 2]>,
    pub streets: Vec<Street>,
}

fn dist(p: [f32; 2], q: [f32; 2]) -> f32 {
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

/// Closest point to `p` on segment `a`-`b`, as (parameter 0..1, distance).
fn project(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (t, dist(p, [a[0] + t * dx, a[1] + t * dy]))
}

/// Where segments `p`-`q` and `a`-`b` cross strictly inside both, as the
/// parameters along each. Parallel segments never cross.
fn crossing(p: [f32; 2], q: [f32; 2], a: [f32; 2], b: [f32; 2]) -> Option<(f32, f32)> {
    let r = [q[0] - p[0], q[1] - p[1]];
    let s = [b[0] - a[0], b[1] - a[1]];
    let denom = r[0] * s[1] - r[1] * s[0];
    if denom.abs() < 1e-6 * (r[0].hypot(r[1]) * s[0].hypot(s[1])).max(1e-9) {
        return None;
    }
    let ap = [a[0] - p[0], a[1] - p[1]];
    let t = (ap[0] * s[1] - ap[1] * s[0]) / denom;
    let u = (ap[0] * r[1] - ap[1] * r[0]) / denom;
    let eps = 1e-4;
    (t > eps && t < 1.0 - eps && u > eps && u < 1.0 - eps).then_some((t, u))
}

impl StreetMap {
    pub fn new() -> StreetMap {
        StreetMap::default()
    }

    fn pos(&self, n: NodeId) -> [f32; 2] {
        self.nodes[n as usize]
    }

    fn add_node(&mut self, p: [f32; 2]) -> NodeId {
        self.nodes.push(p);
        (self.nodes.len() - 1) as NodeId
    }

    /// The street joining `a` and `b`, either way round.
    pub fn find(&self, a: NodeId, b: NodeId) -> Option<usize> {
        self.streets
            .iter()
            .position(|s| (s.a, s.b) == (a, b) || (s.a, s.b) == (b, a))
    }

    /// Nearest node within `radius` metres that some street uses.
    pub fn nearest_node(&self, p: [f32; 2], radius: f32) -> Option<NodeId> {
        let mut used = vec![false; self.nodes.len()];
        for s in &self.streets {
            used[s.a as usize] = true;
            used[s.b as usize] = true;
        }
        let mut best = None;
        let mut best_d = radius;
        for (i, &q) in self.nodes.iter().enumerate() {
            let d = dist(p, q);
            if used[i] && d <= best_d {
                best_d = d;
                best = Some(i as NodeId);
            }
        }
        best
    }

    /// Splits street `i` at parameter `t` (0..1 from `a` to `b`) and
    /// returns the new middle node.
    fn split(&mut self, i: usize, t: f32) -> NodeId {
        let s = self.streets[i];
        let (pa, pb) = (self.pos(s.a), self.pos(s.b));
        let m = self.add_node([pa[0] + t * (pb[0] - pa[0]), pa[1] + t * (pb[1] - pa[1])]);
        self.streets[i] = Street {
            a: s.a,
            b: m,
            kind: s.kind,
        };
        self.streets.push(Street {
            a: m,
            b: s.b,
            kind: s.kind,
        });
        m
    }

    /// A node at `p` on a street: an existing node within [`ON_NODE_M`],
    /// else the street within `within` metres is split at the point
    /// nearest `p`. `None` if no street is that near.
    pub fn node_on_street(&mut self, p: [f32; 2], within: f32) -> Option<NodeId> {
        if let Some(n) = self.nearest_node(p, ON_NODE_M) {
            return Some(n);
        }
        let mut best: Option<(usize, f32, f32)> = None;
        for (i, s) in self.streets.iter().enumerate() {
            if s.kind == StreetKind::Removed {
                continue;
            }
            let (t, d) = project(p, self.pos(s.a), self.pos(s.b));
            if d <= within && best.is_none_or(|b| d < b.2) {
                best = Some((i, t, d));
            }
        }
        let (i, t, _) = best?;
        let s = self.streets[i];
        Some(match t {
            t if t <= 0.0 => s.a,
            t if t >= 1.0 => s.b,
            t => self.split(i, t),
        })
    }

    /// The node an end of a new road should use: an existing node within
    /// [`SNAP_M`], else a point on a street within [`SNAP_M`] (split
    /// there), else a new node.
    fn snap_or_add(&mut self, p: [f32; 2]) -> NodeId {
        if let Some(n) = self.nearest_node(p, SNAP_M) {
            return n;
        }
        let mut best: Option<(usize, f32, f32)> = None;
        for (i, s) in self.streets.iter().enumerate() {
            let (t, d) = project(p, self.pos(s.a), self.pos(s.b));
            if d <= SNAP_M && best.is_none_or(|b| d < b.2) {
                best = Some((i, t, d));
            }
        }
        match best {
            // A projection at an end would have snapped to that node above
            // unless the end is far along a long street; split inside only.
            Some((i, t, _)) if t > 0.0 && t < 1.0 => self.split(i, t),
            _ => self.add_node(p),
        }
    }

    /// Draws a road of `kind` from `from` to `to` (metres). Returns the
    /// nodes along the new road in order, or an empty list if both ends
    /// snap to the same node.
    pub fn draw(&mut self, from: [f32; 2], to: [f32; 2], kind: StreetKind) -> Vec<NodeId> {
        let a = self.snap_or_add(from);
        let b = self.snap_or_add(to);
        if a == b {
            return Vec::new();
        }
        let path = self.draw_between(a, b, kind);
        self.planarize();
        path
    }

    /// Draws a road of `kind` along a polyline (metres), such as a curve
    /// from [`crate::curve::Shape::vertices`]. The two ends snap like
    /// [`StreetMap::draw`]; points in between stay where they are, joining
    /// an existing node only if one is within [`JOIN_M`]. With `closed` the
    /// last point is the first node again (a ring). Every piece crosses
    /// and splits streets like a straight road. Returns the nodes along the
    /// road in order, or an empty list if it collapses to one node.
    pub fn draw_path(
        &mut self,
        points: &[[f32; 2]],
        closed: bool,
        kind: StreetKind,
    ) -> Vec<NodeId> {
        let path = self.path_unplanarized(points, closed, kind);
        self.planarize();
        path
    }

    /// Draws many roads at once, each a polyline as in
    /// [`StreetMap::draw_path`] (points, closed, kind), in order, and
    /// returns the nodes along each. The same map as drawing them one by
    /// one, but the float safety net runs once at the end rather than
    /// after every road, so laying out a whole town stays fast.
    pub fn draw_paths(&mut self, roads: &[(Vec<[f32; 2]>, bool, StreetKind)]) -> Vec<Vec<NodeId>> {
        let paths = roads
            .iter()
            .map(|(points, closed, kind)| self.path_unplanarized(points, *closed, *kind))
            .collect();
        self.planarize();
        paths
    }

    /// [`StreetMap::draw_path`] without the final planarize.
    fn path_unplanarized(
        &mut self,
        points: &[[f32; 2]],
        closed: bool,
        kind: StreetKind,
    ) -> Vec<NodeId> {
        let n = points.len();
        if n < 2 || (closed && n < 4) {
            return Vec::new();
        }
        let first = self.snap_or_add(points[0]);
        let mut nodes = vec![first];
        for &p in &points[1..n - 1] {
            let node = match self.nearest_node(p, JOIN_M) {
                Some(m) => m,
                None => self.add_node(p),
            };
            nodes.push(node);
        }
        nodes.push(if closed {
            first
        } else {
            self.snap_or_add(points[n - 1])
        });
        nodes.dedup();
        if nodes.len() < 2 || (nodes.len() == 2 && nodes[0] == nodes[1]) {
            return Vec::new();
        }
        let mut path = vec![nodes[0]];
        for w in nodes.windows(2) {
            if w[0] == w[1] {
                continue;
            }
            let piece = self.draw_between(w[0], w[1], kind);
            path.extend_from_slice(&piece[1..]);
        }
        path
    }

    /// Links node `a` to node `b` with a straight road: splits every
    /// street it crosses, joins nodes it passes over, cuts it into blocks.
    /// Does not run [`StreetMap::planarize`].
    fn draw_between(&mut self, a: NodeId, b: NodeId, kind: StreetKind) -> Vec<NodeId> {
        let (pa, pb) = (self.pos(a), self.pos(b));

        // Junctions along the way: existing streets the road crosses
        // (split them), and existing nodes it passes right over.
        let mut stops: Vec<(f32, NodeId)> = vec![(0.0, a), (1.0, b)];
        let mut i = 0;
        while i < self.streets.len() {
            let s = self.streets[i];
            if [s.a, s.b].contains(&a) || [s.a, s.b].contains(&b) {
                i += 1;
                continue;
            }
            if let Some((t, u)) = crossing(pa, pb, self.pos(s.a), self.pos(s.b)) {
                let (sa, sb) = (self.pos(s.a), self.pos(s.b));
                let x = [pa[0] + t * (pb[0] - pa[0]), pa[1] + t * (pb[1] - pa[1])];
                if dist(x, sa) < JOIN_M {
                    // Crosses right at an end of that street: meet there.
                    stops.push((t, s.a));
                } else if dist(x, sb) < JOIN_M {
                    stops.push((t, s.b));
                } else if dist(x, pa) < JOIN_M || dist(x, pb) < JOIN_M {
                    // Crosses right next to the new road's own end: run that
                    // street through the end node instead.
                    let end = if dist(x, pa) < JOIN_M { a } else { b };
                    self.streets.swap_remove(i);
                    self.link(s.a, end, s.kind);
                    self.link(end, s.b, s.kind);
                    continue; // Slot i now holds a street not yet checked.
                } else {
                    let m = self.split(i, u);
                    stops.push((t, m));
                }
            }
            i += 1;
        }
        let len = dist(pa, pb);
        for (n, &q) in self.nodes.iter().enumerate() {
            let n = n as NodeId;
            if n == a || n == b {
                continue;
            }
            let (t, d) = project(q, pa, pb);
            if d < 0.5 && t > 0.0 && t < 1.0 && self.streets.iter().any(|s| s.a == n || s.b == n) {
                stops.push((t, n));
            }
        }
        stops.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        stops.dedup_by_key(|s| s.1);

        // Link consecutive junctions, cutting long pieces into blocks.
        // Junctions closer together than MIN_SEGMENT_M are skipped (the
        // road runs from the earlier one), except the far end itself.
        let mut path = vec![a];
        let (mut t0, mut n0) = stops[0];
        for (k, &(t1, n1)) in stops.iter().enumerate().skip(1) {
            let piece = (t1 - t0) * len;
            let last = k + 1 == stops.len();
            if piece < MIN_SEGMENT_M && !last {
                continue;
            }
            // A hair over a block (float noise) is still one block.
            let blocks = (piece / MAX_BLOCK_M - 1e-4).ceil().max(1.0) as u32;
            let mut prev = n0;
            for j in 1..blocks {
                let t = t0 + (t1 - t0) * j as f32 / blocks as f32;
                let m = self.add_node([pa[0] + t * (pb[0] - pa[0]), pa[1] + t * (pb[1] - pa[1])]);
                self.link(prev, m, kind);
                path.push(m);
                prev = m;
            }
            self.link(prev, n1, kind);
            path.push(n1);
            (t0, n0) = (t1, n1);
        }
        path
    }

    /// Safety net for float corner cases (crossings a hair from a node):
    /// splits any two streets that still cross without sharing a node.
    fn planarize(&mut self) {
        let mut i = 0;
        while i < self.streets.len() {
            let s = self.streets[i];
            let (sa, sb) = (self.pos(s.a), self.pos(s.b));
            let mut j = i + 1;
            while j < self.streets.len() {
                let t = self.streets[j];
                let shares = [s.a, s.b].contains(&t.a) || [s.a, s.b].contains(&t.b);
                if !shares {
                    if let Some((u, _)) = crossing(sa, sb, self.pos(t.a), self.pos(t.b)) {
                        let m = self.split(i, u);
                        self.streets[j] = Street {
                            a: t.a,
                            b: m,
                            kind: t.kind,
                        };
                        self.streets.push(Street {
                            a: m,
                            b: t.b,
                            kind: t.kind,
                        });
                        // Street i is now shorter: check it again from the start.
                        i = i.wrapping_sub(1);
                        break;
                    }
                }
                j += 1;
            }
            i = i.wrapping_add(1);
        }
    }

    /// Adds or rebuilds the street between `a` and `b`.
    fn link(&mut self, a: NodeId, b: NodeId, kind: StreetKind) {
        if a == b {
            return;
        }
        match self.find(a, b) {
            Some(i) => self.streets[i].kind = kind,
            None => self.streets.push(Street { a, b, kind }),
        }
    }

    /// Rebuilds the street between `a` and `b` as `kind`; `Removed` takes
    /// it away. Returns false if no street joins them.
    pub fn set_kind(&mut self, a: NodeId, b: NodeId, kind: StreetKind) -> bool {
        let Some(i) = self.find(a, b) else {
            return false;
        };
        if kind == StreetKind::Removed {
            self.streets.remove(i);
        } else {
            self.streets[i].kind = kind;
        }
        true
    }

    /// The routable graph: both directions of every street, lengths from
    /// node positions, with positions attached.
    pub fn to_graph(&self) -> Graph {
        let mut specs = Vec::with_capacity(2 * self.streets.len());
        for s in &self.streets {
            let length_m = dist(self.pos(s.a), self.pos(s.b));
            for (from, to) in [(s.a, s.b), (s.b, s.a)] {
                specs.push(EdgeSpec {
                    from,
                    to,
                    length_m,
                    speed_mps: s.kind.speed_mps(),
                    modes: s.kind.modes(),
                });
            }
        }
        Graph::from_edges(self.nodes.len(), &specs).with_positions(self.nodes.clone())
    }

    /// Length of a street in metres.
    pub fn length(&self, s: &Street) -> f32 {
        dist(self.pos(s.a), self.pos(s.b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;
    use crate::{dijkstra, Profile};

    const L: StreetKind = StreetKind::Local;

    #[test]
    fn long_roads_are_cut_into_blocks() {
        let mut m = StreetMap::new();
        let path = m.draw([0.0, 0.0], [1000.0, 0.0], L);
        assert_eq!(path.len(), 11);
        assert_eq!(m.streets.len(), 10);
        for s in &m.streets {
            assert!((m.length(s) - 100.0).abs() < 1e-3);
        }
    }

    #[test]
    fn crossing_roads_meet_at_a_junction() {
        let mut m = StreetMap::new();
        m.draw([0.0, 50.0], [100.0, 50.0], L);
        m.draw([50.0, 0.0], [50.0, 100.0], StreetKind::Avenue);
        assert_eq!(m.nodes.len(), 5);
        assert_eq!(m.streets.len(), 4);
        let g = m.to_graph();
        // From the west end of the first road to the south end of the second.
        let d = dijkstra(&g, 0, Profile::Walk);
        assert!(d.iter().all(|x| x.is_some()), "every node reachable: {d:?}");
    }

    #[test]
    fn ends_snap_to_nodes_and_streets() {
        let mut m = StreetMap::new();
        m.draw([0.0, 0.0], [100.0, 0.0], L);
        // Ends 5 m from the first road's end: snaps to that node.
        m.draw([105.0, 3.0], [105.0, 90.0], L);
        assert_eq!(m.nodes.len(), 3);
        // An end 8 m from the middle of a street: a T-junction splits it.
        m.draw([50.0, 8.0], [50.0, 90.0], L);
        assert_eq!(m.streets.len(), 4);
        let mid = m
            .nearest_node([50.0, 0.0], 1.0)
            .expect("split node on the road");
        assert_eq!(
            m.streets
                .iter()
                .filter(|s| s.a == mid || s.b == mid)
                .count(),
            3
        );
    }

    #[test]
    fn every_kind_reads_back_from_its_edges() {
        use StreetKind::*;
        for kind in [CarFree, Alley, Local, Avenue, Expressway] {
            let mut m = StreetMap::new();
            m.draw([0.0, 0.0], [57.3, 0.0], kind);
            assert_eq!(StreetKind::of_edge(&m.to_graph().out_edges(0)[0]), kind);
        }
        // Even the shortest car-free pieces, whose length rounds to 1 m.
        for kind in [CarFree, Alley] {
            for len in [MIN_SEGMENT_M, 1.49] {
                let spec = EdgeSpec {
                    from: 0,
                    to: 1,
                    length_m: len,
                    speed_mps: kind.speed_mps(),
                    modes: kind.modes(),
                };
                let g = Graph::from_edges(2, &[spec]);
                assert_eq!(StreetKind::of_edge(&g.out_edges(0)[0]), kind, "{len} m");
            }
        }
    }

    #[test]
    fn alleys_are_for_walking_and_slow_cycling() {
        let mut m = StreetMap::new();
        m.draw([0.0, 0.0], [90.0, 0.0], StreetKind::Alley);
        m.draw([0.0, 100.0], [90.0, 100.0], StreetKind::CarFree);
        let g = m.to_graph();
        let time = |from: NodeId, p: Profile| dijkstra(&g, from, p)[from as usize + 1];
        let (alley, wide) = (0, 2);
        assert_eq!(time(alley, Profile::Car), None);
        // Walking is the same pace; cycling is slower in the alley.
        assert_eq!(time(alley, Profile::Walk), time(wide, Profile::Walk));
        assert!(time(alley, Profile::Bike).unwrap() > time(wide, Profile::Bike).unwrap());
    }

    #[test]
    fn redrawing_a_street_changes_its_kind() {
        let mut m = StreetMap::new();
        m.draw([0.0, 0.0], [100.0, 0.0], L);
        m.draw([0.0, 0.0], [100.0, 0.0], StreetKind::CarFree);
        assert_eq!(m.streets.len(), 1);
        assert_eq!(m.streets[0].kind, StreetKind::CarFree);
        assert!(m.set_kind(1, 0, StreetKind::Removed));
        assert!(m.streets.is_empty());
        assert!(!m.set_kind(0, 1, L));
    }

    #[test]
    fn a_circle_is_a_closed_ring_of_true_length() {
        use crate::curve::{polyline_length, Shape};
        let mut m = StreetMap::new();
        let ring = Shape::Circle {
            centre: [0.0, 0.0],
            radius: 60.0,
        }
        .vertices();
        let path = m.draw_path(&ring, true, L);
        assert_eq!(path.first(), path.last(), "the ring closes on itself");
        assert_eq!(m.streets.len(), ring.len() - 1);
        assert_eq!(m.nodes.len(), ring.len() - 1);
        // Every node joins exactly two streets: no stray dead ends.
        for n in 0..m.nodes.len() as NodeId {
            let deg = m.streets.iter().filter(|s| s.a == n || s.b == n).count();
            assert_eq!(deg, 2);
        }
        // Walking right round is the ring's length, near 2πr.
        let g = m.to_graph();
        let total: f32 = m.streets.iter().map(|s| m.length(s)).sum();
        assert!((total - polyline_length(&ring)).abs() < 0.01);
        assert!((total / (2.0 * std::f32::consts::PI * 60.0) - 1.0).abs() < 0.003);
        let opposite = path[path.len() / 2];
        let ms = dijkstra(&g, path[0], Profile::Walk)[opposite as usize].unwrap();
        let metres = ms as f32 / 1000.0 * crate::WALK_SPEED_MPS;
        assert!(
            (metres - total / 2.0).abs() < 0.03 * total,
            "{metres} vs half of {total}"
        );
    }

    #[test]
    fn a_curve_across_streets_makes_junctions() {
        use crate::curve::Shape;
        let mut m = StreetMap::new();
        // Three parallel streets running north, 100 m apart.
        for x in [100.0, 200.0, 300.0] {
            m.draw([x, -200.0], [x, 400.0], L);
        }
        let streets_before = m.streets.len();
        // A bend from the west sweeping north-east across all three.
        let bend = Shape::Bend {
            from: [0.0, 0.0],
            control: [250.0, 0.0],
            to: [400.0, 300.0],
        };
        let path = m.draw_path(&bend.vertices(), false, StreetKind::Avenue);
        // Each crossing is a junction of four streets on the new road.
        let crossings = path
            .iter()
            .filter(|&&n| m.streets.iter().filter(|s| s.a == n || s.b == n).count() == 4)
            .count();
        assert_eq!(crossings, 3);
        assert!(m.streets.len() > streets_before + 3);
        let g = m.to_graph();
        let d = dijkstra(&g, path[0], Profile::Walk);
        assert!(d.iter().enumerate().all(|(i, x)| x.is_some()
            || !m
                .streets
                .iter()
                .any(|s| s.a as usize == i || s.b as usize == i)));
    }

    #[test]
    fn a_curve_ends_snap_like_a_straight_road() {
        use crate::curve::Shape;
        let mut m = StreetMap::new();
        m.draw([0.0, 0.0], [200.0, 0.0], L);
        let bend = Shape::Bend {
            from: [5.0, 4.0],
            control: [100.0, 150.0],
            to: [196.0, -3.0],
        };
        let path = m.draw_path(&bend.vertices(), false, L);
        assert_eq!(path[0], 0);
        let far = m.nearest_node([200.0, 0.0], 0.1).unwrap();
        assert_eq!(
            *path.last().unwrap(),
            far,
            "joins the far end of the street"
        );
    }

    /// Oracle test: drawing many roads in one batch gives the same network
    /// as drawing them one by one: the same total length and a map that
    /// is still planar.
    #[test]
    fn a_batch_draws_like_one_road_at_a_time() {
        use crate::curve::Shape;
        for seed in 0..20 {
            let mut rng = Rng::new(seed);
            let mut pt = || [rng.below(800) as f32, rng.below(800) as f32];
            let roads: Vec<(Vec<[f32; 2]>, bool, StreetKind)> = (0..16)
                .map(|k| {
                    let shape = match k % 4 {
                        0 => Shape::Straight {
                            from: pt(),
                            to: pt(),
                        },
                        1 => Shape::Freeform(vec![pt(), pt(), pt()]),
                        2 => Shape::Bend {
                            from: pt(),
                            control: pt(),
                            to: pt(),
                        },
                        _ => Shape::Circle {
                            centre: pt(),
                            radius: 30.0 + (k * 7) as f32,
                        },
                    };
                    (shape.vertices(), shape.is_closed(), L)
                })
                .collect();
            let mut one = StreetMap::new();
            for (pts, closed, kind) in &roads {
                one.draw_path(pts, *closed, *kind);
            }
            let mut batch = StreetMap::new();
            let paths = batch.draw_paths(&roads);
            assert_eq!(paths.len(), roads.len());
            let total = |m: &StreetMap| m.streets.iter().map(|s| m.length(s) as f64).sum::<f64>();
            let (a, b) = (total(&one), total(&batch));
            assert!(
                (a - b).abs() < 1e-3 * a,
                "seed {seed}: {a} m one by one, {b} m in a batch"
            );
            for (i, s) in batch.streets.iter().enumerate() {
                for t in &batch.streets[i + 1..] {
                    if ![s.a, s.b].iter().any(|n| [t.a, t.b].contains(n)) {
                        if let Some((u, v)) = crossing(
                            batch.pos(s.a),
                            batch.pos(s.b),
                            batch.pos(t.a),
                            batch.pos(t.b),
                        ) {
                            assert!(
                                u.min(1.0 - u) < 1e-2 || v.min(1.0 - v) < 1e-2,
                                "seed {seed}: streets cross without a junction"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Property test: random curves and circles keep the map planar, with
    /// no piece longer than a block and no duplicated street.
    #[test]
    fn random_curves_keep_the_map_clean() {
        use crate::curve::Shape;
        for seed in 0..30 {
            let mut rng = Rng::new(seed);
            let mut m = StreetMap::new();
            let mut pt = || [rng.below(800) as f32, rng.below(800) as f32];
            for k in 0..14 {
                let shape = match k % 3 {
                    0 => Shape::Bend {
                        from: pt(),
                        control: pt(),
                        to: pt(),
                    },
                    1 => Shape::Freeform(vec![pt(), pt(), pt(), pt()]),
                    _ => {
                        let c = pt();
                        Shape::Circle {
                            centre: c,
                            radius: 20.0 + (c[0] % 150.0),
                        }
                    }
                };
                m.draw_path(&shape.vertices(), shape.is_closed(), L);
            }
            for (i, s) in m.streets.iter().enumerate() {
                assert_ne!(s.a, s.b);
                let len = m.length(s);
                assert!(
                    len <= MAX_BLOCK_M + 1e-2,
                    "seed {seed}: street {i} is {len} m"
                );
                for t in &m.streets[i + 1..] {
                    let same = (s.a, s.b) == (t.a, t.b) || (s.a, s.b) == (t.b, t.a);
                    assert!(!same, "seed {seed}: duplicate street");
                    if ![s.a, s.b].iter().any(|n| [t.a, t.b].contains(n)) {
                        if let Some((u, v)) =
                            crossing(m.pos(s.a), m.pos(s.b), m.pos(t.a), m.pos(t.b))
                        {
                            assert!(
                                u.min(1.0 - u) < 1e-2 || v.min(1.0 - v) < 1e-2,
                                "seed {seed}: streets cross without a junction"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Property test: whatever is drawn, the map stays planar (streets
    /// only meet at nodes), blocks stay short, and nothing is duplicated.
    #[test]
    fn random_drawing_keeps_the_map_clean() {
        for seed in 0..60 {
            let mut rng = Rng::new(seed);
            let mut m = StreetMap::new();
            let mut pt = || [rng.below(1000) as f32, rng.below(1000) as f32];
            for _ in 0..40 {
                let (a, b) = (pt(), pt());
                m.draw(a, b, L);
            }
            for (i, s) in m.streets.iter().enumerate() {
                assert_ne!(s.a, s.b);
                let len = m.length(s);
                assert!(
                    len <= MAX_BLOCK_M + 1e-2,
                    "seed {seed}: street {i} is {len} m"
                );
                assert!(len > 1e-3, "seed {seed}: street {i} is {len} m");
                for t in &m.streets[i + 1..] {
                    let same = (s.a, s.b) == (t.a, t.b) || (s.a, s.b) == (t.b, t.a);
                    assert!(!same, "seed {seed}: duplicate street");
                    let shares_node = [s.a, s.b].iter().any(|n| [t.a, t.b].contains(n));
                    if !shares_node {
                        let hit = crossing(m.pos(s.a), m.pos(s.b), m.pos(t.a), m.pos(t.b));
                        // Allow float noise right at an end.
                        if let Some((u, v)) = hit {
                            assert!(
                                u.min(1.0 - u) < 1e-2 || v.min(1.0 - v) < 1e-2,
                                "seed {seed}: streets {s:?} {:?} {:?} and {t:?} {:?} {:?} cross without a junction at {u} {v}", m.pos(s.a), m.pos(s.b), m.pos(t.a), m.pos(t.b)
                            );
                        }
                    }
                }
            }
            let g = m.to_graph();
            assert_eq!(g.edge_count(), 2 * m.streets.len());
        }
    }
}
