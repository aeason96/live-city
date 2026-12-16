//! Parcels and the buildings on them.

use crate::lots::Lot;
use lc_network::NodeId;

/// Milliseconds in a simulated day.
pub const MS_PER_DAY: u64 = 24 * 60 * 60 * 1000;

pub type ParcelId = u32;
pub type BuildingId = u32;

/// What a piece of floor space is used for. A building can mix any of
/// these, floor by floor; nothing restricts which uses go where.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Use {
    Housing,
    /// Shops, cafes, restaurants.
    Retail,
    Office,
    /// Light industry, workshops, logistics.
    Workshop,
    /// Schools, libraries, clinics: built by the city, not developers.
    Civic,
}

pub const USES: [Use; 5] = [
    Use::Housing,
    Use::Retail,
    Use::Office,
    Use::Workshop,
    Use::Civic,
];

impl Use {
    pub fn index(self) -> usize {
        self as usize
    }

    /// Floor area per unit: per home, or per job for workplaces.
    pub fn m2_per_unit(self) -> f32 {
        match self {
            Use::Housing => 75.0,
            Use::Retail => 40.0,
            Use::Office => 20.0,
            Use::Workshop => 60.0,
            Use::Civic => 30.0,
        }
    }
}

/// A piece of land that can hold one building.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Parcel {
    /// Network node its front door opens onto.
    pub node: NodeId,
    pub area_m2: f32,
    /// Where it lies, if laid out along a street (see [`Lot`]): the front
    /// edge along the sidewalk, and how deep it reaches behind it. Zero for
    /// parcels without a shape.
    pub front: [[f32; 2]; 2],
    pub depth_m: f32,
    /// The street it faces, by its end nodes; both are `node` for parcels
    /// without a street layout.
    pub street: [NodeId; 2],
    /// How steep the ground under it is, rise over run: hillside lots need
    /// retaining walls and stepped foundations. Zero on flat land.
    pub grade: f32,
    /// Can vans and lorries reach its door? Not on an alley, so no
    /// workshop or depot can work there.
    pub vehicle_access: bool,
}

/// Land the city keeps for everyone instead of leaving to developers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Public {
    /// Grass, trees and paths, open to all. Homes within a short walk of
    /// one are worth more, and people go there in their free time.
    Park,
    /// A primary school: children who live nearest it go there.
    School,
    /// A library: people go there in their free time and on errands.
    Library,
    /// A clinic: doctors, nurses and a pharmacy; people go there on errands.
    Clinic,
}

/// Every kind of public land, in the order the viewer numbers them from 1.
pub const PUBLICS: [Public; 4] = [
    Public::Park,
    Public::School,
    Public::Library,
    Public::Clinic,
];

impl Public {
    /// Storeys of the building the city puts up (0 for a park).
    pub fn floors(self) -> u8 {
        match self {
            Public::Park => 0,
            Public::School | Public::Library => 2,
            Public::Clinic => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Public::Park => "park",
            Public::School => "school",
            Public::Library => "library",
            Public::Clinic => "clinic",
        }
    }
}

/// Share of its lot a public building covers; the rest is a yard or
/// forecourt.
pub const PUBLIC_COVERAGE: f32 = 0.6;

/// Side of a square of park on open ground (see [`ParkCell`]), metres.
pub const PARK_CELL_M: f32 = 5.0;

/// A square of park on open ground, off the lots: where a park reaches
/// past the lots along its street, across gaps between them or back
/// from any street. Cell (x, y) covers [x, x + 1) × [y, y + 1) times
/// [`PARK_CELL_M`]. It counts as park at `node`, the street corner
/// nearest it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ParkCell {
    pub x: i32,
    pub y: i32,
    pub node: NodeId,
}

impl ParkCell {
    /// The cell holding point (x, y), as (x, y) indices.
    pub fn index_of(x: f32, y: f32) -> (i32, i32) {
        (
            (x / PARK_CELL_M).floor() as i32,
            (y / PARK_CELL_M).floor() as i32,
        )
    }

    pub fn centre(&self) -> [f32; 2] {
        cell_centre((self.x, self.y))
    }
}

/// Middle of cell `c` (see [`ParkCell`]).
pub fn cell_centre(c: (i32, i32)) -> [f32; 2] {
    [
        (c.0 as f32 + 0.5) * PARK_CELL_M,
        (c.1 as f32 + 0.5) * PARK_CELL_M,
    ]
}

/// A building: a footprint, a height and floor space per use.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Building {
    pub parcel: ParcelId,
    pub footprint_m2: f32,
    pub floors: u8,
    /// Floor area per use, indexed by [`Use::index`].
    pub floor_m2: [f32; 5],
    /// Parking spaces provided on site.
    pub parking: u32,
    /// Simulated day construction started on.
    pub built_day: u32,
    /// When construction started, ms after midnight of `built_day`.
    #[serde(default)]
    pub start_ms: u32,
    /// How long construction takes, ms. Zero (as in older saves): it
    /// stands finished from the start of `built_day`.
    #[serde(default)]
    pub build_ms: u32,
    /// Floor area of each home, for buildings of large homes (see
    /// [`LARGE_HOME_M2`]); 0 for homes of the ordinary
    /// [`Use::m2_per_unit`].
    #[serde(default)]
    pub home_m2: f32,
    /// Set on land the city keeps for the public (a park); `None` for
    /// everything developers build. Developers never buy or replace it.
    #[serde(default)]
    pub public: Option<Public>,
}

/// Floor area of a large home: a big house in its own grounds, for the
/// households who can pay for space.
pub const LARGE_HOME_M2: f32 = 300.0;

impl Building {
    /// A park filling lot `parcel` of `area_m2`, laid out on `day`.
    pub fn park(parcel: ParcelId, area_m2: f32, day: u32) -> Building {
        Building {
            parcel,
            footprint_m2: area_m2,
            floors: 0,
            floor_m2: [0.0; 5],
            parking: 0,
            built_day: day,
            start_ms: 0,
            build_ms: 0,
            public: Some(Public::Park),
            home_m2: 0.0,
        }
    }

    pub fn is_park(&self) -> bool {
        self.public == Some(Public::Park)
    }

    /// What the city puts up on lot `parcel` of `area_m2` for `kind`, on
    /// `day`: a park, or a building of civic floor space covering
    /// [`PUBLIC_COVERAGE`] of the lot.
    pub fn public(kind: Public, parcel: ParcelId, area_m2: f32, day: u32) -> Building {
        if kind == Public::Park {
            return Building::park(parcel, area_m2, day);
        }
        let footprint = area_m2 * PUBLIC_COVERAGE;
        let mut floor_m2 = [0.0; 5];
        floor_m2[Use::Civic.index()] = footprint * kind.floors() as f32;
        Building {
            parcel,
            footprint_m2: footprint,
            floors: kind.floors(),
            floor_m2,
            parking: 0,
            built_day: day,
            start_ms: 0,
            build_ms: 0,
            public: Some(kind),
            home_m2: 0.0,
        }
    }

    /// Simulation time (ms) at which it is finished and can be lived and
    /// worked in.
    pub fn ready_ms(&self) -> u64 {
        self.built_day as u64 * MS_PER_DAY + self.start_ms as u64 + self.build_ms as u64
    }

    /// Is it finished at simulation time `t_ms`?
    pub fn ready_by(&self, t_ms: u64) -> bool {
        self.ready_ms() <= t_ms
    }

    pub fn total_floor_m2(&self) -> f32 {
        self.floor_m2.iter().sum()
    }

    /// Homes or jobs of one use.
    pub fn units(&self, u: Use) -> f32 {
        if u == Use::Housing && self.home_m2 > 0.0 {
            self.floor_m2[u.index()] / self.home_m2
        } else {
            self.floor_m2[u.index()] / u.m2_per_unit()
        }
    }

    /// Does it hold large homes (see [`Building::home_m2`])?
    pub fn has_large_homes(&self) -> bool {
        self.home_m2 > Use::Housing.m2_per_unit() && self.floor_m2[Use::Housing.index()] > 0.0
    }

    /// Is more than one use present? (Mixed use is the norm, not the
    /// exception, in walkable places.)
    pub fn is_mixed_use(&self) -> bool {
        self.floor_m2.iter().filter(|&&a| a > 0.0).count() > 1
    }
}

/// All land in the city. At most one building per parcel.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Land {
    pub parcels: Vec<Parcel>,
    pub buildings: Vec<Building>,
    /// Building standing on each parcel, if any.
    pub occupant: Vec<Option<BuildingId>>,
    /// The lots on either side of each lot along its street (sharing its
    /// front start and front end), if any: who would share a party wall.
    pub neighbours: Vec<[Option<ParcelId>; 2]>,
    /// Park on open ground, off the lots, sorted by (x, y).
    #[serde(default)]
    pub park_cells: Vec<ParkCell>,
}

impl Parcel {
    /// Corners of a laid-out lot, in order: front start, front end, back
    /// end, back start (the lot reaches back on the left of its front).
    /// All four are the front start for parcels without a shape.
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let [p, q] = self.front;
        let len = (q[0] - p[0]).hypot(q[1] - p[1]).max(1e-6);
        let (nx, ny) = (-(q[1] - p[1]) / len, (q[0] - p[0]) / len);
        let (bx, by) = (nx * self.depth_m, ny * self.depth_m);
        [p, q, [q[0] + bx, q[1] + by], [p[0] + bx, p[1] + by]]
    }

    /// Whether the point lies on this laid-out lot.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let [p, q] = self.front;
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let len = dx.hypot(dy);
        if len <= 0.0 || self.depth_m <= 0.0 {
            return false;
        }
        let (rx, ry) = (x - p[0], y - p[1]);
        let along = (rx * dx + ry * dy) / len;
        let back = (rx * -dy + ry * dx) / len;
        (0.0..=len).contains(&along) && (0.0..=self.depth_m).contains(&back)
    }
}

impl Parcel {
    /// How far the point lies from this laid-out lot: 0 on it.
    pub fn distance_to(&self, x: f32, y: f32) -> f32 {
        if self.contains(x, y) {
            return 0.0;
        }
        let c = self.corners();
        (0..4)
            .map(|k| segment_distance([x, y], c[k], c[(k + 1) % 4]))
            .fold(f32::MAX, f32::min)
    }
}

/// Distance from `p` to the segment a-b.
pub fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = (dx * dx + dy * dy).max(1e-9);
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

impl Land {
    /// The park cell at index `c`, if the city keeps one there.
    pub fn park_cell(&self, c: (i32, i32)) -> Option<usize> {
        self.park_cells
            .binary_search_by_key(&c, |k| (k.x, k.y))
            .ok()
    }

    /// Adds a park cell; false if there already was one.
    pub fn add_park_cell(&mut self, cell: ParkCell) -> bool {
        match self
            .park_cells
            .binary_search_by_key(&(cell.x, cell.y), |k| (k.x, k.y))
        {
            Ok(_) => false,
            Err(i) => {
                self.park_cells.insert(i, cell);
                true
            }
        }
    }

    /// Removes the park cell at `c`; false if there was none.
    pub fn remove_park_cell(&mut self, c: (i32, i32)) -> bool {
        match self.park_cell(c) {
            Some(i) => {
                self.park_cells.remove(i);
                true
            }
            None => false,
        }
    }

    /// Whether cell `c` touches a park: a park cell beside it (corners
    /// too), or a park lot within three quarters of a cell of its middle
    /// (so the cell meets the lot, give or take a metre).
    pub fn touches_park(&self, c: (i32, i32)) -> bool {
        let beside = (-1..=1).any(|dx| {
            (-1..=1).any(|dy| (dx, dy) != (0, 0) && self.park_cell((c.0 + dx, c.1 + dy)).is_some())
        });
        let [x, y] = cell_centre(c);
        beside
            || self
                .buildings
                .iter()
                .filter(|b| b.is_park())
                .any(|b| self.parcels[b.parcel as usize].distance_to(x, y) <= PARK_CELL_M * 0.75)
    }

    /// Total park area, lots and open ground, m².
    pub fn park_m2(&self) -> f32 {
        let lots: f32 = self
            .buildings
            .iter()
            .filter(|b| b.is_park())
            .map(|b| self.parcels[b.parcel as usize].area_m2)
            .sum();
        lots + self.park_cells.len() as f32 * PARK_CELL_M * PARK_CELL_M
    }

    /// The laid-out lot under a point, if any.
    pub fn parcel_at(&self, x: f32, y: f32) -> Option<ParcelId> {
        self.parcels
            .iter()
            .position(|p| p.contains(x, y))
            .map(|i| i as ParcelId)
    }

    pub fn add_parcel(&mut self, node: NodeId, area_m2: f32) -> ParcelId {
        self.parcels.push(Parcel {
            node,
            area_m2,
            front: [[0.0; 2]; 2],
            depth_m: 0.0,
            street: [node, node],
            grade: 0.0,
            vehicle_access: true,
        });
        self.occupant.push(None);
        self.neighbours.push([None, None]);
        (self.parcels.len() - 1) as ParcelId
    }

    /// Adds a parcel for a lot along a street.
    pub fn add_lot(&mut self, lot: &Lot) -> ParcelId {
        let id = self.add_parcel(lot.node, lot.area_m2());
        let p = &mut self.parcels[id as usize];
        p.front = lot.front;
        p.depth_m = lot.depth_m;
        p.street = lot.street;
        id
    }

    /// Land laid out as `lots`, one parcel each, with no buildings yet.
    pub fn from_lots(lots: &[Lot]) -> Land {
        let mut land = Land::default();
        for lot in lots {
            land.add_lot(lot);
        }
        // Lots touch where one's front ends and the next one's begins.
        let key = |p: [f32; 2]| ((p[0] * 4.0).round() as i64, (p[1] * 4.0).round() as i64);
        let mut starts = std::collections::BTreeMap::new();
        for (i, lot) in lots.iter().enumerate() {
            starts.insert(key(lot.front[0]), i as ParcelId);
        }
        for (i, lot) in lots.iter().enumerate() {
            if let Some(&j) = starts.get(&key(lot.front[1])) {
                if j as usize != i {
                    land.neighbours[i][1] = Some(j);
                    land.neighbours[j as usize][0] = Some(i as ParcelId);
                }
            }
        }
        land
    }

    /// How far a building reaches back from its street, metres: its
    /// footprint over the lot's width, at least 6 m, within the lot.
    pub fn built_depth(&self, b: &Building) -> f32 {
        let p = &self.parcels[b.parcel as usize];
        let [f0, f1] = p.front;
        let width = (f1[0] - f0[0]).hypot(f1[1] - f0[1]).max(1.0);
        (b.footprint_m2 / width).max(6.0).min(p.depth_m)
    }

    /// Every built lot along a street, with how deep its building reaches.
    pub fn built_lots(&self) -> Vec<(Lot, f32)> {
        self.buildings
            .iter()
            .filter(|b| self.parcels[b.parcel as usize].depth_m > 0.0)
            .map(|b| {
                let p = &self.parcels[b.parcel as usize];
                let lot = Lot {
                    node: p.node,
                    street: p.street,
                    front: p.front,
                    depth_m: p.depth_m,
                };
                (lot, self.built_depth(b))
            })
            .collect()
    }

    /// Replaces the parcels with a new layout after the streets changed.
    /// A building stays, on the new parcel, where a new lot has the same
    /// front (to 0.25 m) and is deep enough for it; a building whose lot
    /// was cut up by the new streets is gone. Returns how many buildings
    /// were demolished.
    ///
    /// Public land is the city's, so a new street only takes the strip it
    /// runs on: a park or public building whose lot was cut moves onto the
    /// new lots standing on its old ground (a park onto all of them, a
    /// public building onto the largest), sized to them.
    pub fn relayout(&mut self, lots: &[Lot]) -> usize {
        // Lots keyed by their front edge, rounded to a 0.25 m grid.
        let key = |front: &[[f32; 2]; 2]| {
            let q = |v: f32| (v * 4.0).round() as i64;
            (
                q(front[0][0]),
                q(front[0][1]),
                q(front[1][0]),
                q(front[1][1]),
            )
        };
        let mut new_by_key = std::collections::BTreeMap::new();
        for (i, lot) in lots.iter().enumerate() {
            new_by_key.insert(key(&lot.front), i);
        }
        let mut land = Land::from_lots(lots);
        let mut demolished = 0;
        let mut moved = Vec::new();
        for b in &self.buildings {
            let old = &self.parcels[b.parcel as usize];
            let depth = self.built_depth(b);
            match (b.public, new_by_key.get(&key(&old.front))) {
                (Some(kind), Some(&i)) if land.occupant[i].is_none() => {
                    // The same front: the city keeps it, however much of
                    // the depth is left.
                    let same = (lots[i].depth_m - old.depth_m).abs() <= 0.25;
                    if !same && kind == Public::Park {
                        // The rest of its ground may now face the new
                        // street: that stays park too.
                        moved.push((*old, kind, b.built_day, true));
                    }
                    land.build(if same {
                        Building {
                            parcel: i as ParcelId,
                            ..*b
                        }
                    } else {
                        Building::public(kind, i as ParcelId, lots[i].area_m2(), b.built_day)
                    });
                }
                (None, Some(&i))
                    if land.occupant[i].is_none() && depth <= lots[i].depth_m + 0.25 =>
                {
                    land.build(Building {
                        parcel: i as ParcelId,
                        ..*b
                    });
                }
                (Some(kind), _) => moved.push((*old, kind, b.built_day, false)),
                (None, _) => demolished += 1,
            }
        }
        // Public land whose lot was cut: onto the new lots on its ground,
        // after every building that kept its lot.
        for (old, kind, day, kept) in moved {
            let on_old = (0..lots.len()).filter(|&i| {
                let [a, b, c, d] = lots[i].corners();
                let mid = [
                    (a[0] + b[0] + c[0] + d[0]) / 4.0,
                    (a[1] + b[1] + c[1] + d[1]) / 4.0,
                ];
                land.occupant[i].is_none() && old.contains(mid[0], mid[1])
            });
            let targets: Vec<usize> = if kind == Public::Park {
                on_old.collect()
            } else {
                on_old
                    .max_by(|&i, &j| {
                        lots[i]
                            .area_m2()
                            .total_cmp(&lots[j].area_m2())
                            .then(j.cmp(&i))
                    })
                    .into_iter()
                    .collect()
            };
            if targets.is_empty() && !kept {
                demolished += 1;
            }
            for i in targets {
                land.build(Building::public(
                    kind,
                    i as ParcelId,
                    lots[i].area_m2(),
                    day,
                ));
            }
        }
        // Park on open ground stays off the new lots. A new lot standing
        // mostly on it is park too; the rest of the lots take theirs back.
        let cells = std::mem::take(&mut self.park_cells);
        let mut covered = vec![0.0f32; lots.len()];
        let mut under = Vec::with_capacity(cells.len());
        for c in &cells {
            let [x, y] = c.centre();
            let p = land.parcel_at(x, y);
            if let Some(p) = p {
                covered[p as usize] += PARK_CELL_M * PARK_CELL_M;
            }
            under.push(p);
        }
        for (p, &m2) in covered.iter().enumerate() {
            if m2 >= 0.5 * lots[p].area_m2() && land.occupant[p].is_none() {
                land.build(Building::park(p as ParcelId, lots[p].area_m2(), 0));
            }
        }
        for (c, p) in cells.iter().zip(under) {
            if p.is_none() {
                land.park_cells.push(*c);
            }
        }
        *self = land;
        demolished
    }

    /// One parcel per node of a grid of square blocks (a block of side
    /// `block_m` is shared by its four corners).
    pub fn one_parcel_per_node(node_count: usize, block_m: f32) -> Land {
        let mut land = Land::default();
        for n in 0..node_count as NodeId {
            land.add_parcel(n, block_m * block_m / 4.0);
        }
        land
    }

    /// Puts `b` on its parcel, replacing anything already there. Returns
    /// the new building's id.
    pub fn build(&mut self, b: Building) -> BuildingId {
        let p = b.parcel as usize;
        match self.occupant[p] {
            Some(old) => {
                self.buildings[old as usize] = b;
                old
            }
            None => {
                self.buildings.push(b);
                let id = (self.buildings.len() - 1) as BuildingId;
                self.occupant[p] = Some(id);
                id
            }
        }
    }

    /// What the city keeps on parcel `p`, if anything (see [`Public`]).
    pub fn public_use(&self, p: usize) -> Option<Public> {
        self.occupant
            .get(p)
            .copied()
            .flatten()
            .and_then(|b| self.buildings[b as usize].public)
    }

    /// Takes the building on parcel `p` down, leaving an empty lot.
    /// Returns what stood there.
    pub fn clear(&mut self, p: usize) -> Option<Building> {
        let id = self.occupant.get_mut(p)?.take()? as usize;
        let gone = self.buildings.swap_remove(id);
        if let Some(moved) = self.buildings.get(id) {
            self.occupant[moved.parcel as usize] = Some(id as BuildingId);
        }
        Some(gone)
    }

    /// Floor area of the city's own buildings of `kind` at each node.
    pub fn public_floor_by_node(&self, kind: Public, node_count: usize) -> Vec<f32> {
        let mut out = vec![0.0; node_count];
        for b in self.buildings.iter().filter(|b| b.public == Some(kind)) {
            out[self.parcels[b.parcel as usize].node as usize] += b.total_floor_m2();
        }
        out
    }

    /// Park area at each network node: parks count at the node their
    /// lot's front opens onto.
    pub fn park_m2_by_node(&self, node_count: usize) -> Vec<f32> {
        let mut out = vec![0.0; node_count];
        for b in self.buildings.iter().filter(|b| b.is_park()) {
            let p = &self.parcels[b.parcel as usize];
            out[p.node as usize] += p.area_m2;
        }
        for c in &self.park_cells {
            if let Some(a) = out.get_mut(c.node as usize) {
                *a += PARK_CELL_M * PARK_CELL_M;
            }
        }
        out
    }

    /// Total floor area of one use at each network node.
    pub fn floor_by_node(&self, u: Use, node_count: usize) -> Vec<f32> {
        self.floor_by_node_ready(u, node_count, u64::MAX)
    }

    /// Floor area of one use at each node in buildings finished by
    /// simulation time `t_ms` (see [`Building::ready_by`]).
    pub fn floor_by_node_ready(&self, u: Use, node_count: usize, t_ms: u64) -> Vec<f32> {
        let mut out = vec![0.0; node_count];
        for b in self.buildings.iter().filter(|b| b.ready_by(t_ms)) {
            let node = self.parcels[b.parcel as usize].node as usize;
            out[node] += b.floor_m2[u.index()];
        }
        out
    }

    /// Homes or jobs of one use at each network node.
    pub fn units_by_node(&self, u: Use, node_count: usize) -> Vec<f32> {
        let mut out = vec![0.0; node_count];
        for b in &self.buildings {
            out[self.parcels[b.parcel as usize].node as usize] += b.units(u);
        }
        out
    }

    /// Homes or jobs of one use at each node in buildings finished by
    /// simulation time `t_ms`.
    pub fn units_by_node_ready(&self, u: Use, node_count: usize, t_ms: u64) -> Vec<f32> {
        let mut out = vec![0.0; node_count];
        for b in self.buildings.iter().filter(|b| b.ready_by(t_ms)) {
            out[self.parcels[b.parcel as usize].node as usize] += b.units(u);
        }
        out
    }

    /// Large homes (see [`Building::home_m2`]) at each network node, in
    /// buildings finished by simulation time `t_ms`.
    pub fn large_homes_by_node_ready(&self, node_count: usize, t_ms: u64) -> Vec<f32> {
        let mut out = vec![0.0; node_count];
        for b in self
            .buildings
            .iter()
            .filter(|b| b.ready_by(t_ms) && b.has_large_homes())
        {
            out[self.parcels[b.parcel as usize].node as usize] += b.units(Use::Housing);
        }
        out
    }

    /// Share of buildings with more than one use.
    pub fn mixed_use_share(&self) -> f64 {
        if self.buildings.is_empty() {
            return 0.0;
        }
        self.buildings.iter().filter(|b| b.is_mixed_use()).count() as f64
            / self.buildings.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oracle: a point is on a convex lot if it is on the inner side of
    /// all four edges of its corner polygon.
    fn inside_polygon(c: &[[f32; 2]; 4], x: f32, y: f32) -> bool {
        (0..4).all(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]) >= -1e-3
        })
    }

    #[test]
    fn parcel_at_finds_the_lot_under_a_point() {
        let mut rng = lc_network::rng::Rng::new(5);
        let mut land = Land::default();
        for i in 0..60u32 {
            let p = land.add_parcel(i, 0.0);
            let a = rng.unit_f64() as f32 * std::f32::consts::TAU;
            let (x, y) = (i as f32 * 100.0, (i % 7) as f32 * 100.0);
            let w = 8.0 + 20.0 * rng.unit_f64() as f32;
            let parcel = &mut land.parcels[p as usize];
            parcel.front = [[x, y], [x + w * a.cos(), y + w * a.sin()]];
            parcel.depth_m = 10.0 + 30.0 * rng.unit_f64() as f32;
        }
        for _ in 0..5_000 {
            let (x, y) = (
                rng.unit_f64() as f32 * 6_100.0 - 50.0,
                rng.unit_f64() as f32 * 800.0 - 50.0,
            );
            let oracle =
                (0..land.parcels.len()).find(|&i| inside_polygon(&land.parcels[i].corners(), x, y));
            let found = land.parcel_at(x, y).map(|p| p as usize);
            // Lots here do not overlap, so the answer is unique up to edges.
            if let (Some(o), Some(f)) = (oracle, found) {
                assert_eq!(o, f, "at ({x}, {y})");
            } else {
                assert_eq!(oracle.is_some(), found.is_some(), "at ({x}, {y})");
            }
        }
        // A lot's own middle is on it.
        let c = land.parcels[3].corners();
        let mid = [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0];
        assert_eq!(land.parcel_at(mid[0], mid[1]), Some(3));
    }

    #[test]
    fn rebuild_replaces_and_units_count() {
        let mut land = Land::one_parcel_per_node(4, 100.0);
        assert_eq!(land.parcels[0].area_m2, 2_500.0);
        let mut floor = [0.0; 5];
        floor[Use::Housing.index()] = 750.0;
        let b = Building {
            parcel: 2,
            footprint_m2: 250.0,
            floors: 3,
            floor_m2: floor,
            parking: 0,
            built_day: 0,
            start_ms: 0,
            build_ms: 0,
            home_m2: 0.0,
            public: None,
        };
        let id = land.build(b);
        assert_eq!(land.units_by_node(Use::Housing, 4)[2], 10.0);
        assert!(!land.buildings[id as usize].is_mixed_use());
        floor[Use::Retail.index()] = 200.0;
        let id2 = land.build(Building {
            floor_m2: floor,
            ..b
        });
        assert_eq!(id, id2);
        assert_eq!(land.buildings.len(), 1);
        assert!(land.buildings[0].is_mixed_use());
        assert_eq!(land.mixed_use_share(), 1.0);
    }

    #[test]
    fn homes_open_only_once_built() {
        let mut land = Land::one_parcel_per_node(2, 100.0);
        let mut floor = [0.0; 5];
        floor[Use::Housing.index()] = 750.0;
        land.build(Building {
            parcel: 1,
            footprint_m2: 250.0,
            floors: 3,
            floor_m2: floor,
            parking: 0,
            built_day: 5,
            start_ms: 8 * 3_600_000,
            build_ms: 4 * 3_600_000,
            home_m2: 0.0,
            public: None,
        });
        // Started at 08:00 on day 5, four hours' work: lived in from noon.
        let at = |d: u64, h: u64| d * MS_PER_DAY + h * 3_600_000;
        for (t, homes) in [
            (at(4, 23), 0.0),
            (at(5, 9), 0.0),
            (at(5, 11), 0.0),
            (at(5, 12), 10.0),
            (at(30, 0), 10.0),
        ] {
            assert_eq!(
                land.units_by_node_ready(Use::Housing, 2, t)[1],
                homes,
                "at {t}"
            );
        }
        assert_eq!(land.units_by_node(Use::Housing, 2)[1], 10.0);
    }

    #[test]
    fn relayout_keeps_buildings_on_unchanged_lots() {
        let lot = |x: f32| Lot {
            node: 0,
            street: [0, 1],
            front: [[x, 0.0], [x + 14.0, 0.0]],
            depth_m: 28.0,
        };
        let mut land = Land::from_lots(&[lot(0.0), lot(14.0), lot(28.0)]);
        assert_eq!(land.parcels[1].area_m2, 14.0 * 28.0);
        assert_eq!(
            land.neighbours,
            vec![[None, Some(1)], [Some(0), Some(2)], [Some(1), None]]
        );
        let b = Building {
            parcel: 0,
            footprint_m2: 200.0,
            floors: 3,
            floor_m2: [600.0, 0.0, 0.0, 0.0, 0.0],
            parking: 0,
            built_day: 4,
            start_ms: 0,
            build_ms: 0,
            home_m2: 0.0,
            public: None,
        };
        land.build(Building { parcel: 2, ..b });
        land.build(Building { parcel: 1, ..b });
        // A new street cuts the middle lot to 12 m, through its 14 m deep
        // building: it goes. A lot cut to 20 m still holds its building.
        let gone = land.relayout(&[
            Lot {
                depth_m: 20.0,
                ..lot(28.0)
            },
            lot(0.0),
            Lot {
                depth_m: 12.0,
                ..lot(14.0)
            },
        ]);
        assert_eq!(gone, 1);
        assert_eq!(land.buildings.len(), 1);
        assert_eq!(land.parcels.len(), 3);
        let kept = land.buildings[0];
        assert_eq!(kept.parcel, 0);
        assert_eq!(land.parcels[0].front[0], [28.0, 0.0]);
        assert_eq!(land.occupant[0], Some(0));
        assert_eq!(kept.built_day, 4);
    }

    #[test]
    fn parks_stay_through_relayout_and_clearing_keeps_ids_straight() {
        let lot = |x: f32| Lot {
            node: x as NodeId,
            street: [0, 1],
            front: [[x, 0.0], [x + 14.0, 0.0]],
            depth_m: 28.0,
        };
        let mut land = Land::from_lots(&[lot(0.0), lot(14.0), lot(28.0)]);
        let house = Building {
            parcel: 0,
            footprint_m2: 120.0,
            floors: 2,
            floor_m2: [240.0, 0.0, 0.0, 0.0, 0.0],
            parking: 0,
            built_day: 1,
            start_ms: 0,
            build_ms: 0,
            public: None,
            home_m2: 0.0,
        };
        land.build(house);
        land.build(Building { parcel: 2, ..house });
        land.build(Building::park(1, land.parcels[1].area_m2, 3));
        assert_eq!(land.public_use(1), Some(Public::Park));
        assert_eq!(land.public_use(0), None);
        assert_eq!(land.park_m2_by_node(30)[14], 14.0 * 28.0);
        // Clearing the first house moves the last building into its slot.
        let gone = land.clear(0).expect("a house stood there");
        assert_eq!(gone.parcel, 0);
        assert_eq!(land.occupant[0], None);
        for (p, o) in land.occupant.iter().enumerate() {
            if let Some(b) = o {
                assert_eq!(land.buildings[*b as usize].parcel as usize, p);
            }
        }
        // Unchanged streets: the park stays, the whole lot still green.
        assert_eq!(land.relayout(&[lot(0.0), lot(14.0), lot(28.0)]), 0);
        assert_eq!(land.public_use(1), Some(Public::Park));
        assert_eq!(land.clear(1).map(|b| b.is_park()), Some(true));
        assert_eq!(land.clear(1), None);
    }

    #[test]
    fn public_land_survives_a_street_cut_through_it() {
        let lot = |x: f32, depth: f32| Lot {
            node: 0,
            street: [0, 1],
            front: [[x, 0.0], [x + 14.0, 0.0]],
            depth_m: depth,
        };
        let mut land = Land::from_lots(&[lot(0.0, 28.0), lot(14.0, 28.0), lot(28.0, 28.0)]);
        land.build(Building::park(1, land.parcels[1].area_m2, 3));
        land.build(Building::public(
            Public::Library,
            2,
            land.parcels[2].area_m2,
            4,
        ));
        // A street along the back cuts every lot to 16 m deep: same fronts,
        // so each keeps its use, sized to what is left.
        let cut = [lot(0.0, 16.0), lot(14.0, 16.0), lot(28.0, 16.0)];
        assert_eq!(land.relayout(&cut), 0);
        assert_eq!(land.public_use(1), Some(Public::Park));
        assert_eq!(
            land.buildings[land.occupant[1].unwrap() as usize].footprint_m2,
            14.0 * 16.0
        );
        assert_eq!(land.public_use(2), Some(Public::Library));
        // The street is re-cut into lots of other widths: the park goes
        // onto both new lots standing on its ground, the library onto the
        // bigger of its two, and nothing is demolished.
        let shifted = [
            lot(0.0, 16.0),
            Lot {
                front: [[14.0, 0.0], [21.0, 0.0]],
                ..lot(0.0, 16.0)
            },
            Lot {
                front: [[21.0, 0.0], [28.0, 0.0]],
                ..lot(0.0, 16.0)
            },
            Lot {
                front: [[28.0, 0.0], [32.0, 0.0]],
                ..lot(0.0, 16.0)
            },
            Lot {
                front: [[32.0, 0.0], [42.0, 0.0]],
                ..lot(0.0, 16.0)
            },
        ];
        assert_eq!(land.relayout(&shifted), 0);
        let uses: Vec<_> = (0..5).map(|p| land.public_use(p)).collect();
        assert_eq!(
            uses,
            vec![
                None,
                Some(Public::Park),
                Some(Public::Park),
                None,
                Some(Public::Library)
            ]
        );
        assert_eq!(land.park_m2_by_node(1)[0], 14.0 * 16.0);
    }

    #[test]
    fn park_cells_grow_from_a_park_and_keep_off_new_lots() {
        let lot = |x: f32| Lot {
            node: 0,
            street: [0, 1],
            front: [[x, 0.0], [x + 10.0, 0.0]],
            depth_m: 20.0,
        };
        let mut land = Land::from_lots(&[lot(0.0), lot(10.0)]);
        land.build(Building::park(0, land.parcels[0].area_m2, 1));
        let cell = |x, y| ParkCell { x, y, node: 0 };
        // Behind the park lot (it reaches y = 20): touches. Far off: does not.
        assert!(land.touches_park((1, 4)));
        assert!(!land.touches_park((1, 8)));
        assert!(land.add_park_cell(cell(1, 4)));
        assert!(!land.add_park_cell(cell(1, 4)));
        // Now the next one out touches the cell.
        assert!(land.touches_park((1, 5)));
        land.add_park_cell(cell(0, 4));
        land.add_park_cell(cell(1, 5));
        assert_eq!(
            land.park_cells
                .iter()
                .map(|c| (c.x, c.y))
                .collect::<Vec<_>>(),
            vec![(0, 4), (1, 4), (1, 5)]
        );
        assert_eq!(land.park_m2(), 200.0 + 75.0);
        assert_eq!(land.park_m2_by_node(1)[0], 275.0);
        // The park's lot, laid out deeper over two of the cells, stays
        // park; the cells under it go.
        let deep = Lot {
            depth_m: 25.0,
            ..lot(0.0)
        };
        land.relayout(&[deep, lot(10.0)]);
        assert_eq!(
            land.park_cells
                .iter()
                .map(|c| (c.x, c.y))
                .collect::<Vec<_>>(),
            vec![(1, 5)]
        );
        assert!(land.remove_park_cell((1, 5)));
        assert!(!land.remove_park_cell((1, 5)));
    }
}
