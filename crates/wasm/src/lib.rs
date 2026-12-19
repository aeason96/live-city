//! WebAssembly bindings for the browser viewer.
//!
//! The viewer only reads state and pulls levers; every rule stays in the
//! Rust crates. Bulk data crosses the boundary as flat typed arrays (one
//! fixed-size record per item) so the viewer can feed them straight into
//! GPU buffers without per-item objects.

use lc_land::parcels::{PUBLICS, USES};
use lc_network::Profile;
use lc_sim::foot::FootMode;
use lc_sim::scenario::sandbox_town;
use lc_sim::{City, Landform, Shape, StreetKind, Terrain};
use lc_transit::Vehicle;
use wasm_bindgen::prelude::*;

/// Road shapes for [`Sim::draw_shape`].
pub const SHAPE_STRAIGHT: u32 = 0;
pub const SHAPE_BEND: u32 = 1;
pub const SHAPE_FREEFORM: u32 = 2;
pub const SHAPE_CIRCLE: u32 = 3;

/// Floats per building record in [`Sim::buildings`].
pub const BUILDING_STRIDE: usize = 19;
/// Floats per lot record in [`Sim::lots`].
pub const LOT_STRIDE: usize = 9;
/// Floats per mover position: `[x, y, dir_x, dir_y]`.
pub const MOVER_STRIDE: usize = 4;
/// Floats per car record in [`Sim::cars_at`]: a mover plus the car's id.
pub const CAR_STRIDE: usize = MOVER_STRIDE + 1;
/// Floats per person record in [`Sim::people_at`]: a mover, how they
/// travel (0 walking, 1 cycling), the trip's id and the kind of street
/// they are on (`STREET_*`), so the viewer can put them on its sidewalk.
pub const PERSON_STRIDE: usize = MOVER_STRIDE + 3;
/// Values per street record in [`Sim::streets`].
pub const STREET_STRIDE: usize = 4;

/// Cars stop this far beyond a junction's carriageway edge: a 4 m crossing
/// and half a car as the viewer draws it (4.5 m long, 1.5 times life size).
pub const STOP_BEYOND_JUNCTION_M: f32 = 7.5;
/// Centre-to-centre spacing of queued cars as drawn, metres.
pub const QUEUE_SPACING_M: f32 = 8.0;
/// People waiting to cross stand this much closer to the junction than a
/// stopped car: on the kerb just before the crossing.
pub const WAIT_BEHIND_STOP_M: f32 = 4.0;

/// Side of the blank map the viewer shows, metres.
pub const BLANK_WORLD_M: f32 = lc_sim::layout::MAP_SIDE_M;
/// Generated land reaches this far beyond the blank map on every side, so
/// hills and water run on past its edge.
pub const TERRAIN_MARGIN_M: f32 = lc_sim::layout::MAP_MARGIN_M;
/// Spacing of the terrain grid, metres.
pub const TERRAIN_CELL_M: f32 = 25.0;

/// Street kinds in [`Sim::streets`].
pub const STREET_CAR_FREE: u32 = 0;
pub const STREET_LOCAL: u32 = 1;
pub const STREET_AVENUE: u32 = 2;
pub const STREET_EXPRESSWAY: u32 = 3;
pub const STREET_REMOVED: u32 = 4;
pub const STREET_ALLEY: u32 = 5;

/// A running city, owned by the viewer.
/// Radius of the park tool's round brush on open ground, in metres.
const PARK_BRUSH_M: f32 = 8.0;
/// Least park (m²) a brush stroke must add or clear to count as a change.
const PARK_BRUSH_MIN_M2: f32 = 0.5;

#[wasm_bindgen]
pub struct Sim {
    city: City,
    /// Start node of every edge, for placing cars on links.
    edge_from: Vec<u32>,
    /// Traffic signals on the current streets.
    signals: lc_movement::Signals,
    /// Signalised approaches (links ending at a signal), in link order:
    /// the records of [`Sim::signals`] and [`Sim::signal_lights`].
    approaches: Vec<u32>,
    /// Per node: how far back from its centre traffic stops, metres (the
    /// junction's half-width plus the crossing).
    stop_back_m: Vec<f32>,
    /// The day before the last traffic day, kept so trips still under way
    /// at midnight carry on into the next day, and so a viewer can keep
    /// showing a day while the next one is being worked out.
    earlier: Option<Recorded>,
    /// How many times slower than real everything on the streets moves,
    /// see [`Sim::set_slow_motion`].
    slow: u32,
}

/// One traffic day's trips, as recorded for replay.
struct Recorded {
    day: u32,
    drive: Option<lc_sim::RecordedDrive>,
    foot: Option<lc_sim::foot::RecordedFoot>,
}

/// A day in ms.
const DAY_MS: u64 = 86_400_000;

#[wasm_bindgen]
impl Sim {
    /// The demo town: a 4 km grid with trams and a ring bus, no people
    /// yet.
    #[wasm_bindgen(constructor)]
    pub fn new(seed: u32) -> Sim {
        Sim::wrap(sandbox_town(seed as u64))
    }

    /// An empty map for the player to draw on, with 3,000 export jobs
    /// waiting for a city to grow around them.
    pub fn blank(seed: u32) -> Sim {
        Sim::wrap(City::blank(seed as u64, lc_sim::SMALL_TOWN_BASE_JOBS))
    }

    /// An empty map on generated land: `landform` 0 flat, 1 rolling hills,
    /// 2 river valley, 3 lakes, 4 highlands, 5 coast. The same seed and
    /// landform always give the same land.
    pub fn blank_land(seed: u32, landform: u32) -> Sim {
        let form = Landform::ALL
            .get(landform as usize)
            .copied()
            .unwrap_or(Landform::Flat);
        let origin = -TERRAIN_MARGIN_M;
        let size = BLANK_WORLD_M + 2.0 * TERRAIN_MARGIN_M;
        let terrain = Terrain::generate(seed as u64, form, [origin, origin], size, TERRAIN_CELL_M);
        Sim::wrap(City::blank_on(
            seed as u64,
            lc_sim::SMALL_TOWN_BASE_JOBS,
            terrain,
        ))
    }

    /// A ready-made town laid out to fit generated land of `landform`
    /// (numbered as in [`Sim::blank_land`]): streets where the slope
    /// allows, bridges on avenues over short stretches of water, trams and
    /// buses on the avenues. Each seed gives a different town; the streets
    /// can be edited like any drawn map.
    pub fn demo_land(seed: u32, landform: u32) -> Sim {
        let form = Landform::ALL
            .get(landform as usize)
            .copied()
            .unwrap_or(Landform::Flat);
        Sim::wrap(lc_sim::demo::demo_town(
            seed as u64,
            form,
            BLANK_WORLD_M,
            TERRAIN_MARGIN_M,
        ))
    }

    /// A city from a save file made by [`Sim::save`]. It carries on
    /// exactly where the saved one was: same day, same people. Today's
    /// trips are not saved: call [`Sim::replay_today`] to show them. Fails with a message the viewer can show when
    /// the file is not a save, is damaged, or comes from another version
    /// of the save format.
    pub fn load(bytes: &[u8]) -> Result<Sim, String> {
        Sim::from_save(bytes).map_err(|e| e.to_string())
    }

    /// The town a layout file describes (see `lc_sim::layout`), on day 0.
    /// Fails with a message naming what in the layout did not work.
    pub fn from_layout(json: &str) -> Result<Sim, String> {
        lc_sim::layout::build_json(json).map(Sim::wrap)
    }

    /// The city's layout as a readable JSON file named `name`: land,
    /// streets, stations, lines, lights and policies, nothing grown.
    pub fn layout_json(&self, name: &str) -> Result<String, String> {
        lc_sim::layout::to_json(&self.city, name)
    }

    /// The label stored in a save file by [`Sim::save`], read without
    /// loading the city.
    pub fn save_label(bytes: &[u8]) -> Result<String, String> {
        lc_sim::save::read_label(bytes).map_err(|e| e.to_string())
    }

    /// The whole city as a save file, with `label` (any text, such as a
    /// JSON summary for a list of saves) stored readable beside it. The
    /// undo history is not saved.
    pub fn save(&self, label: &str) -> Vec<u8> {
        lc_sim::save::save(&self.city, label)
    }

    /// Version of the save format this build reads and writes.
    pub fn save_version() -> u32 {
        lc_sim::save::SAVE_VERSION
    }

    /// The terrain grid, or empty on flat land: `[origin_x, origin_y,
    /// cell_m, nx, ny]`. Heights in [`Sim::terrain_ground`] and depths in
    /// [`Sim::terrain_water`] are listed row by row, `i + j * nx`, for the
    /// point at `origin + (i, j) * cell_m`.
    pub fn terrain_info(&self) -> Vec<f32> {
        match &self.city.terrain {
            Some(t) => vec![t.origin[0], t.origin[1], t.cell_m, t.nx as f32, t.ny as f32],
            None => Vec::new(),
        }
    }

    /// Ground (or lake bed) height per terrain grid point, metres.
    pub fn terrain_ground(&self) -> Vec<f32> {
        self.city
            .terrain
            .as_ref()
            .map_or(Vec::new(), |t| t.ground.clone())
    }

    /// Water depth per terrain grid point, metres; zero on dry land.
    pub fn terrain_water(&self) -> Vec<f32> {
        self.city
            .terrain
            .as_ref()
            .map_or(Vec::new(), |t| t.water.clone())
    }

    /// The ground as the city stands on it, graded to the streets (see
    /// `City::graded_ground`), on the grid the viewer draws:
    /// `[origin_x, origin_y, cell_m, nx, ny]`, then the height of every
    /// point, then the water depth of every point, row by row (`i + j *
    /// nx`, for the point at `origin + (i, j) * cell_m`). Empty on flat
    /// land.
    pub fn graded_ground(&mut self) -> Vec<f32> {
        let Some(g) = self.city.graded_ground() else {
            return Vec::new();
        };
        let mut out = vec![g.origin[0], g.origin[1], g.cell_m, g.nx as f32, g.ny as f32];
        out.extend_from_slice(&g.height);
        out.extend_from_slice(&g.depth);
        out
    }

    /// Only the heights of [`Sim::graded_ground`], as they are after the
    /// latest edit. Empty on flat land.
    pub fn graded_heights(&mut self) -> Vec<f32> {
        self.city
            .graded_ground()
            .map_or(Vec::new(), |g| g.height.clone())
    }

    /// Height of every node, metres: the ground, or a bridge deck over
    /// water. Empty on flat land.
    pub fn node_heights(&self) -> Vec<f32> {
        self.city.node_heights.clone()
    }

    /// For each record of [`Sim::streets`], in the same order: 1 if the
    /// street crosses water (a bridge), else 0.
    pub fn street_bridges(&self) -> Vec<u8> {
        let recs = self.streets();
        recs.chunks(STREET_STRIDE)
            .map(|r| self.city.is_bridge(r[0], r[1]) as u8)
            .collect()
    }

    /// True for a city drawn on a blank map (the street editor works).
    pub fn editable(&self) -> bool {
        self.city.street_map.is_some()
    }

    /// Side of the square area the viewer shows, metres.
    pub fn world_size(&self) -> f32 {
        if self.editable() {
            // The map it was drawn on: older saves keep their larger map.
            return match &self.city.terrain {
                Some(t) => ((t.nx - 1) as f32 * t.cell_m + 2.0 * t.origin[0]).max(1.0),
                None => self.extent().max(BLANK_WORLD_M),
            };
        }
        self.extent().max(1.0)
    }

    /// The furthest any node reaches east or north, metres.
    fn extent(&self) -> f32 {
        self.city
            .network
            .positions()
            .iter()
            .fold(0f32, |m, p| m.max(p[0]).max(p[1]))
    }

    /// Draws a street of `kind` (a `STREET_*` constant other than removed)
    /// from (x1, y1) to (x2, y2) in metres. Ends snap to nearby nodes and
    /// streets; crossings become junctions. Returns false if nothing was
    /// drawn.
    pub fn draw_street(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, kind: u32) -> bool {
        let Some(kind) = street_kind(kind).filter(|&k| k != StreetKind::Removed) else {
            return false;
        };
        let drawn = !self.city.draw_street([x1, y1], [x2, y2], kind).is_empty();
        self.refresh();
        drawn
    }

    /// Draws a road of `kind` (a `STREET_*` constant other than removed)
    /// shaped by `shape` (a `SHAPE_*` constant) from `points`, flat
    /// metres:
    ///
    /// - `SHAPE_STRAIGHT`: `[x1, y1, x2, y2]`;
    /// - `SHAPE_BEND`: `[x1, y1, cx, cy, x2, y2]`, leaving the start
    ///   towards the control point `c` and reaching the end from it;
    /// - `SHAPE_FREEFORM`: `[x1, y1, x2, y2, ...]`, a smooth road through
    ///   every point;
    /// - `SHAPE_CIRCLE`: `[cx, cy, radius]`.
    ///
    /// Curves become chains of short streets that follow them, so routes,
    /// lots and traffic see the curve's true length. Ends snap like
    /// [`Sim::draw_street`]. Returns false if nothing was drawn.
    pub fn draw_shape(&mut self, shape: u32, points: &[f32], kind: u32) -> bool {
        let Some(kind) = street_kind(kind).filter(|&k| k != StreetKind::Removed) else {
            return false;
        };
        let pt = |i: usize| [points[2 * i], points[2 * i + 1]];
        let shape = match (shape, points.len()) {
            (SHAPE_STRAIGHT, 4) => Shape::Straight {
                from: pt(0),
                to: pt(1),
            },
            (SHAPE_BEND, 6) => Shape::Bend {
                from: pt(0),
                control: pt(1),
                to: pt(2),
            },
            (SHAPE_FREEFORM, n) if n >= 4 && n % 2 == 0 => {
                Shape::Freeform((0..n / 2).map(pt).collect())
            }
            (SHAPE_CIRCLE, 3) => Shape::Circle {
                centre: pt(0),
                radius: points[2],
            },
            _ => return false,
        };
        let drawn = !self.city.draw_shape(&shape, kind).is_empty();
        self.refresh();
        drawn
    }

    /// Nearest node on a street within `radius` metres of (x, y), or -1.
    pub fn nearest_node(&self, x: f32, y: f32, radius: f32) -> i32 {
        if let Some(map) = &self.city.street_map {
            return map.nearest_node([x, y], radius).map_or(-1, |n| n as i32);
        }
        let pos = self.city.network.positions();
        let mut best = (-1, radius);
        for (i, p) in pos.iter().enumerate() {
            let d = ((p[0] - x).powi(2) + (p[1] - y).powi(2)).sqrt();
            if d <= best.1 && !self.city.network.out_edges(i as u32).is_empty() {
                best = (i as i32, d);
            }
        }
        best.0
    }

    /// Adds a transit line through `stops` (node ids, in order), vehicles
    /// leaving each end every `headway_min` minutes. `vehicle`: 0 bus,
    /// 1 tram, 2 metro. Returns false if the line is not valid.
    pub fn add_line(&mut self, vehicle: u32, stops: Vec<u32>, headway_min: u32) -> bool {
        let Some(vehicle) = vehicle_of(vehicle) else {
            return false;
        };
        let label = match vehicle {
            Vehicle::Bus => "Bus",
            Vehicle::Tram => "Tram",
            _ => "Metro",
        };
        let name = format!("{label} {}", self.city.lines.len() + 1);
        let ok = self.city.add_line(lc_sim::LineSpec {
            name,
            vehicle,
            stops,
            headway_min,
        });
        self.refresh();
        ok
    }

    /// The way a line of `vehicle` (0 bus, 1 tram, 2 metro) through `stops`
    /// would run, as the nodes it passes, stops included: buses and trams
    /// follow the streets. Empty if it cannot run, e.g. a stop no bus can
    /// reach. For the preview while a line is drawn.
    pub fn line_path(&self, vehicle: u32, stops: Vec<u32>) -> Vec<u32> {
        let Some(vehicle) = vehicle_of(vehicle) else {
            return Vec::new();
        };
        let mut stops = stops;
        stops.dedup();
        match self.city.line_hops(vehicle, &stops) {
            Some(hops) => join_hops(
                hops.iter().map(|h| h.nodes.as_slice()),
                stops.first().copied(),
            ),
            None => Vec::new(),
        }
    }

    /// Places a station for `vehicle` (0 bus, 1 tram, 2 metro) at `node`.
    /// Returns its index in `stations_json`, or -1 if one is already there
    /// or it cannot stand there (a bus station needs a street cars use, a
    /// tram station one open to walking).
    pub fn place_station(&mut self, vehicle: u32, node: u32) -> i32 {
        // Streets and timetable stay as they are: nothing to refresh.
        let placed = vehicle_of(vehicle).and_then(|v| self.city.place_station(node, v));
        placed.map_or(-1, |i| i as i32)
    }

    /// Places a station for `vehicle` (0 bus, 1 tram, 2 metro) beside the
    /// street the player pointed at (x, y): see `City::place_station_at`.
    /// The street gets a node for its stop and the lots under it are
    /// cleared. Returns its index in `stations_json`, or -1 if it does not
    /// fit there.
    pub fn place_station_at(&mut self, vehicle: u32, x: f32, y: f32) -> i32 {
        let placed = vehicle_of(vehicle).and_then(|v| self.city.place_station_at([x, y], v));
        if placed.is_some() {
            self.refresh();
        }
        placed.map_or(-1, |i| i as i32)
    }

    /// Where a station for `vehicle` pointed at (x, y) would stand (see
    /// `City::station_site`): `[x, y, dir_x, dir_y, fits, c0x, c0y, ..
    /// c3x, c3y]`, its stop on the street's centre line, the way it faces,
    /// 1 if it fits there (else 0), and the corners of the ground it takes.
    /// Empty if no street it can use is near.
    pub fn station_site(&self, vehicle: u32, x: f32, y: f32) -> Vec<f32> {
        let Some(s) = vehicle_of(vehicle).and_then(|v| self.city.station_site([x, y], v)) else {
            return Vec::new();
        };
        let mut out = vec![
            s.at[0],
            s.at[1],
            s.siting.dir[0],
            s.siting.dir[1],
            if s.fits { 1.0 } else { 0.0 },
        ];
        out.extend(s.footprint.iter().flatten());
        out
    }

    /// Removes station `index` and the lines that start or end there.
    pub fn remove_station(&mut self, index: u32) -> bool {
        let ok = self.city.remove_station(index as usize);
        self.refresh();
        ok
    }

    /// Stations as JSON: `[{"node": 12, "vehicle": "bus", "dir": [1, 0],
    /// "outline": [x0, y0, .. x3, y3]}, ...]`, in the order
    /// `remove_station` uses. `dir` (the way it faces along its street,
    /// standing on the right of it) only for a station placed beside its
    /// street; `outline` is the ground it takes (see
    /// `City::station_footprint`), empty if it has no street.
    pub fn stations_json(&self) -> String {
        let items: Vec<String> = self
            .city
            .stations
            .iter()
            .map(|s| {
                let dir = s.siting.map_or(String::new(), |t| {
                    format!(",\"dir\":[{},{}]", t.dir[0], t.dir[1])
                });
                let outline: Vec<String> = self.city.station_footprint(s).map_or(Vec::new(), |f| {
                    f.iter().flatten().map(|v| format!("{v:.2}")).collect()
                });
                format!(
                    "{{\"node\":{},\"vehicle\":\"{}\"{dir},\"outline\":[{}]}}",
                    s.node,
                    vehicle_name(s.vehicle),
                    outline.join(",")
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    /// Removes the drawn line at `index` (its position in `drawn_lines_json`).
    pub fn remove_line(&mut self, index: u32) -> bool {
        let ok = self.city.remove_line(index as usize);
        self.refresh();
        ok
    }

    /// The player's lines as JSON: `[{"name", "vehicle", "stops": [node..],
    /// "headway_min"}, ...]`, in the order `remove_line` uses.
    pub fn drawn_lines_json(&self) -> String {
        let items: Vec<String> = self
            .city
            .lines
            .iter()
            .map(|l| {
                let stops: Vec<String> = l.stops.iter().map(|s| s.to_string()).collect();
                format!(
                    "{{\"name\":{},\"vehicle\":\"{}\",\"stops\":[{}],\"headway_min\":{}}}",
                    json_string(&l.name),
                    vehicle_name(l.vehicle),
                    stops.join(","),
                    l.headway_min
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    /// Undoes the last street or line edit.
    pub fn undo(&mut self) -> bool {
        let ok = self.city.undo();
        self.refresh();
        ok
    }

    pub fn can_undo(&self) -> bool {
        self.city.can_undo()
    }

    /// Current simulated day.
    pub fn day(&self) -> u32 {
        self.city.day() as u32
    }

    pub fn households(&self) -> u32 {
        self.city.population.household_count() as u32
    }

    pub fn people(&self) -> u32 {
        self.city.population.person_count() as u32
    }

    /// Node coordinates in metres as `[x0, y0, x1, y1, ...]`.
    pub fn node_positions(&self) -> Vec<f32> {
        self.city
            .network
            .positions()
            .iter()
            .flat_map(|p| [p[0], p[1]])
            .collect()
    }

    /// One record per two-way street segment (each direction pair is
    /// reported once, from the lower node id): `[from, to, kind, edge]`,
    /// where `kind` is one of the `STREET_*` constants and `edge` is the
    /// index of the `from -> to` edge, for looking up per-edge traffic.
    pub fn streets(&self) -> Vec<u32> {
        let g = &self.city.network;
        let mut out = Vec::new();
        for a in 0..g.node_count() as u32 {
            for i in g.edge_range(a) {
                let e = g.edge(i);
                if a >= e.to {
                    continue;
                }
                out.extend_from_slice(&[a, e.to, street_code(StreetKind::of_edge(e)), i as u32]);
            }
        }
        out
    }

    /// One record per building, [`BUILDING_STRIDE`] floats each:
    /// `[x0, y0, x1, y1, lot_depth_m, footprint_m2, floors, housing_m2,
    /// retail_m2, office_m2, workshop_m2, civic_m2, built_day, wealth,
    /// lane, public, start_h, build_h, parking]`, where `built_day` is the day
    /// construction started on, `start_h` the hour of that day it started
    /// (fractional) and `build_h` how many hours it takes; it is finished
    /// from `built_day * 24 + start_h + build_h` hours (0, 0 for buildings
    /// that stood finished from the start of `built_day`);
    /// `wealth` is how well off its neighbourhood is, 0..1 (see
    /// `City::area_wealth`); `lane` is 1 on a lot no van can reach (an
    /// alley), else 0; `public` is which of the city's buildings it is,
    /// numbered as in [`Sim::public_at`] (0 for any other); `parking` is
    /// how many car spaces it provides. The lot's front edge
    /// runs along the sidewalk from (x0, y0) to (x1, y1); the lot reaches
    /// `lot_depth_m` back from it, on the left of that direction.
    pub fn buildings(&self) -> Vec<f32> {
        let land = &self.city.land;
        let mut out = Vec::with_capacity(land.buildings.len() * BUILDING_STRIDE);
        let wealth = self.city.area_wealth();
        for b in land.buildings.iter().filter(|b| !b.is_park()) {
            let p = &land.parcels[b.parcel as usize];
            let [[x0, y0], [x1, y1]] = p.front;
            out.extend_from_slice(&[x0, y0, x1, y1, p.depth_m, b.footprint_m2, b.floors as f32]);
            for u in USES {
                out.push(b.floor_m2[u.index()]);
            }
            out.push(b.built_day as f32);
            out.push(wealth[b.parcel as usize]);
            out.push(if p.vehicle_access { 0.0 } else { 1.0 });
            out.push(
                b.public
                    .and_then(|k| PUBLICS.iter().position(|&q| q == k))
                    .map_or(0.0, |i| i as f32 + 1.0),
            );
            out.push(b.start_ms as f32 / 3_600_000.0);
            out.push(b.build_ms as f32 / 3_600_000.0);
            out.push(b.parking as f32);
        }
        out
    }

    /// The city's parks, 9 floats each: four corners (as in
    /// [`Sim::lot_outline`]: front start, front end, back end, back start),
    /// then 0 for a lot along a street or 1 for a triangle of park on open
    /// ground (corners a, b, c, c: see [`lc_land::OpenPark::triangles`]).
    /// Parks are not in [`Sim::buildings`].
    pub fn parks(&self) -> Vec<f32> {
        let land = &self.city.land;
        let mut out: Vec<f32> = Vec::new();
        for b in land.buildings.iter().filter(|b| b.is_park()) {
            out.extend(land.parcels[b.parcel as usize].corners().iter().flatten());
            out.push(0.0);
        }
        for park in &land.open_parks {
            for [a, b, c] in park.triangles() {
                out.extend([a[0], a[1], b[0], b[1], c[0], c[1], c[0], c[1], 1.0]);
            }
        }
        out
    }

    /// Every laid-out lot, [`LOT_STRIDE`] floats each: `[x0, y0, x1, y1,
    /// depth_m, area_m2, lane, public, built]`, where the front edge runs along
    /// the sidewalk from (x0, y0) to (x1, y1) and the lot reaches
    /// `depth_m` back on its left (as in [`Sim::buildings`]); `lane` is 1
    /// on a lot no van can reach; `public` is what the city keeps there,
    /// numbered as in [`Sim::public_at`]; `built` is 1 where anything
    /// stands (a park too), 0 on an empty lot. Lots without a shape are left
    /// out. The viewer previews parks and public buildings on these.
    pub fn lots(&self) -> Vec<f32> {
        let land = &self.city.land;
        let mut out = Vec::with_capacity(land.parcels.len() * LOT_STRIDE);
        for (i, p) in land.parcels.iter().enumerate() {
            if p.depth_m <= 0.0 {
                continue;
            }
            let [[x0, y0], [x1, y1]] = p.front;
            let public = land
                .public_use(i)
                .and_then(|k| PUBLICS.iter().position(|&q| q == k))
                .map_or(0, |k| k + 1);
            let lane = if p.vehicle_access { 0.0 } else { 1.0 };
            let built = if land.occupant[i].is_some() { 1.0 } else { 0.0 };
            out.extend_from_slice(&[
                x0,
                y0,
                x1,
                y1,
                p.depth_m,
                p.area_m2,
                lane,
                public as f32,
                built,
            ]);
        }
        out
    }

    /// How the city builds on a lot, for previews: the share of the lot a
    /// public building covers, then the storeys of each public kind
    /// numbered as in [`Sim::public_at`] (park, school, library, clinic,
    /// high school, college).
    pub fn public_forms(&self) -> Vec<f32> {
        let mut out = vec![lc_land::parcels::PUBLIC_COVERAGE];
        out.extend(PUBLICS.iter().map(|k| k.floors() as f32));
        out
    }

    /// Makes the lot under (x, y) a park (`on`), or gives a park back to
    /// developers as an empty lot. Off the lots, lays out (or clears) park
    /// on the open ground round it (a round brush of radius [`PARK_BRUSH_M`]
    /// that never covers lots, streets, stations or water). Returns false
    /// if nothing changed.
    pub fn set_park_at(&mut self, x: f32, y: f32, on: bool) -> bool {
        match self.city.land.parcel_at(x, y) {
            Some(p) => self.city.set_park(p as usize, on),
            None => self.city.paint_open_park(x, y, PARK_BRUSH_M, on) > PARK_BRUSH_MIN_M2,
        }
    }

    /// Paints park at (x, y), as a stroke of the park brush does: the lot
    /// there becomes a park only if it is empty (see [`City::paint_park`]);
    /// off the lots, the open ground around it. Never takes anything
    /// down. Returns false if nothing changed.
    pub fn paint_park_at(&mut self, x: f32, y: f32) -> bool {
        match self.city.land.parcel_at(x, y) {
            Some(p) => self.city.paint_park(p as usize),
            None => self.city.paint_open_park(x, y, PARK_BRUSH_M, true) > PARK_BRUSH_MIN_M2,
        }
    }

    /// What the city keeps on the lot under (x, y): 0 nothing (or no
    /// lot), 1 a park, 2 a school, 3 a library, 4 a clinic, 5 a high
    /// school, 6 a college.
    pub fn public_at(&self, x: f32, y: f32) -> u32 {
        let land = &self.city.land;
        match land.parcel_at(x, y) {
            Some(p) => land
                .public_use(p as usize)
                .and_then(|k| PUBLICS.iter().position(|&q| q == k))
                .map_or(0, |i| i as u32 + 1),
            None => u32::from(land.open_park_at(x, y).is_some()),
        }
    }

    /// Puts the city's `kind` (numbered as in [`Sim::public_at`]) on the
    /// lot under (x, y), taking down what stood there; 0 gives whatever
    /// the city kept there back to developers. Returns false if there is
    /// no lot there or nothing changed.
    pub fn set_public_at(&mut self, x: f32, y: f32, kind: u32) -> bool {
        let kind = match kind {
            0 => None,
            k => match PUBLICS.get(k as usize - 1) {
                Some(&k) => Some(k),
                None => return false,
            },
        };
        match self.city.land.parcel_at(x, y) {
            Some(p) => self.city.set_public(p as usize, kind),
            None => false,
        }
    }

    /// Whether the lot under (x, y) is a park.
    pub fn is_park_at(&self, x: f32, y: f32) -> bool {
        let land = &self.city.land;
        match land.parcel_at(x, y) {
            Some(p) => land.public_use(p as usize) == Some(lc_land::Public::Park),
            None => land.open_park_at(x, y).is_some(),
        }
    }

    /// Transit lines as JSON: `[{"name": "Tram 1", "vehicle": "tram",
    /// "nodes": [..], "path": [..]}, ...]`: `nodes` are the stops, `path`
    /// every node the vehicles pass along the streets, stops included.
    pub fn lines_json(&self) -> String {
        let tt = &self.city.timetable;
        let items: Vec<String> = tt
            .routes
            .iter()
            .map(|r| {
                let vehicle = vehicle_name(r.vehicle);
                let nodes: Vec<String> = r
                    .stops
                    .iter()
                    .map(|&s| tt.stops[s as usize].node.to_string())
                    .collect();
                format!(
                    "{{\"name\":{},\"vehicle\":\"{vehicle}\",\"nodes\":[{}],\"path\":[{}]}}",
                    json_string(&r.name),
                    nodes.join(","),
                    route_path(r, tt).join(",")
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    /// Households that moved in today: `[seconds after midnight,
    /// households, people]` per arrival, in time order (see
    /// `City::grow_day`).
    pub fn arrivals_today(&self) -> Vec<u32> {
        self.city
            .arrivals_today
            .iter()
            .flat_map(|a| [a.at_ms / 1000, a.households, a.people])
            .collect()
    }

    /// Advances one day of growth: developers build, people move in.
    /// Returns the number of households that arrived.
    pub fn grow_day(&mut self) -> u32 {
        self.city.grow_day(0.1)
    }

    /// Plans everyone's trips and drives one day of traffic. Returns the
    /// day's summary as JSON.
    pub fn traffic_day(&mut self) -> String {
        let trips = self.city.trips.len();
        let s = self.city.run_traffic_day().clone();
        self.day_json(&s, trips)
    }

    /// One day of a running city: overnight growth, then the day's
    /// traffic, as one calendar day. Returns the traffic summary as JSON.
    /// The day before stays on hand, so a viewer can keep showing it until
    /// its own clock reaches midnight, and trips still under way at
    /// midnight carry on into the new day.
    pub fn live_day(&mut self) -> String {
        self.earlier = Some(Recorded {
            day: self.day(),
            drive: self.city.last_drive.take(),
            foot: self.city.last_foot.take(),
        });
        let s = self.city.live_day(0.1);
        self.day_json(&s, 0)
    }

    /// The summary of today's traffic, as [`Sim::live_day`] returned it,
    /// if today's traffic has been worked out; empty otherwise.
    pub fn today_json(&self) -> String {
        match &self.city.last_day {
            Some(s) if s.day == self.city.day() && self.city.last_drive.is_some() => {
                self.day_json(s, 0)
            }
            _ => String::new(),
        }
    }

    /// Plans and drives today's trips again to show them, as after
    /// loading a save (which keeps no trips), without learning from them:
    /// the days after go exactly as they would have. Returns today's
    /// summary as [`Sim::today_json`] does, or empty if today has had no
    /// traffic day.
    pub fn replay_today(&mut self) -> String {
        if !self.city.replay_today() {
            return String::new();
        }
        self.today_json()
    }

    /// Today's traffic again (after an edit), without moving the clock.
    pub fn rerun_today(&mut self) -> String {
        let s = self.city.rerun_today();
        self.day_json(&s, 0)
    }

    fn day_json(&self, s: &lc_sim::DayStats, trips_before: usize) -> String {
        let trips = self.city.trips.len().max(trips_before);
        format!(
            "{{\"day\":{},\"trips\":{},\"car_trips\":{},\"mean_car_minutes\":{:.3},\"congestion_index\":{:.3}}}",
            s.day,
            trips,
            s.car_trips,
            s.mean_car_minutes,
            s.congestion_index()
        )
    }

    /// Daily car volume per edge from the last traffic day (empty before
    /// the first one). Index with the `edge` field of [`Sim::streets`].
    pub fn link_volume(&self) -> Vec<u32> {
        self.city
            .last_day
            .as_ref()
            .map(|d| d.link_volume.clone())
            .unwrap_or_default()
    }

    /// Shows everything on the streets `slow` times slower than real:
    /// walkers, cyclists, cars, buses, trams, metro and rail alike, so
    /// they keep their real speeds relative to one another at any clock
    /// speed. Each trip still leaves at its real time; only its pace is
    /// stretched, and one trip in `slow` is shown, so as many people and
    /// vehicles are on the street as really are. Whole numbers only, at
    /// least 1 (real speed).
    pub fn set_slow_motion(&mut self, slow: f64) {
        self.slow = slow.round().clamp(1.0, 10_000.0) as u32;
    }

    /// Whether trip `id` is one shown in slow motion. Slowed `slow` times,
    /// each trip stays on the street `slow` times as long, so showing every
    /// trip would put `slow` times as many people and cars on the street
    /// as really are. One trip in `slow` is shown instead, picked by a
    /// hash of its id so the ones shown are spread over the town, and the
    /// numbers on screen match the real ones. Buses and trams are thinned
    /// the same way by their timetable.
    fn shown(&self, id: u32) -> bool {
        if self.slow <= 1 {
            return true;
        }
        let mut x = id.wrapping_add(0x9E37_79B9).wrapping_mul(0x85EB_CA6B);
        x ^= x >> 13;
        x = x.wrapping_mul(0xC2B2_AE35);
        x ^= x >> 16;
        x.is_multiple_of(self.slow)
    }

    /// The pace set with [`Sim::set_slow_motion`].
    pub fn slow_motion(&self) -> u32 {
        self.slow
    }

    /// Cars on the road at `t_ms` (ms since midnight) during the last
    /// traffic `day` (or the day before it, see [`Sim::live_day`]),
    /// [`CAR_STRIDE`] floats each: `[x, y, dir_x, dir_y, id]`,
    /// where `dir` is the unit direction of travel and `id` stays the same
    /// for one car all day. Empty before the first traffic day. Cars move
    /// at the pace set by [`Sim::set_slow_motion`]; queues stack up behind
    /// the first car, and a car facing a red light stops before the
    /// crossing.
    pub fn cars_at(&self, t_ms: f64, day: u32) -> Vec<f32> {
        let mut cars = Vec::new();
        for (drive, _, t) in self.replay(t_ms, day) {
            let Some(drive) = drive else { continue };
            let all = drive.cars_detailed(t, self.slow as f64);
            cars.extend(all.into_iter().filter(|c| self.shown(c.journey)));
        }
        // Front to back along each link, so queues stack up behind the
        // first car instead of piling onto one spot.
        cars.sort_by(|a, b| {
            a.link
                .cmp(&b.link)
                .then(b.progress.total_cmp(&a.progress))
                .then(a.journey.cmp(&b.journey))
        });
        let pos = self.city.network.positions();
        let mut out = Vec::with_capacity(cars.len() * CAR_STRIDE);
        let mut room = f32::INFINITY;
        for (k, c) in cars.iter().enumerate() {
            let a = self.edge_from[c.link as usize];
            let b = self.city.network.edge(c.link as usize).to;
            let ([ax, ay], [bx, by]) = (pos[a as usize], pos[b as usize]);
            let len = (bx - ax).hypot(by - ay).max(1e-3);
            if k == 0 || cars[k - 1].link != c.link {
                room = len;
            }
            // A car held at a light stops before the crossing, and one
            // ending its trip at a junction with lights parks before it
            // rather than in the middle of the crossing.
            let parks = c.last && self.signals.at(b).is_some();
            let stop = if parks || self.held(c).is_some() {
                len - self.stop_back_m[b as usize]
            } else {
                len
            };
            let d = (c.progress.min(1.0) * len).min(stop).min(room).max(0.0);
            room = d - QUEUE_SPACING_M;
            self.push_mover(&mut out, a, b, d / len);
            out.push(c.journey as f32);
        }
        out
    }

    /// Every signalised approach on the current streets, 3 values each:
    /// `[node, from, phase]`: the junction, the node the approach comes
    /// from, and which of the junction's two phases it belongs to. Traffic
    /// on it stops `stop_back` metres before the node (see
    /// [`Sim::signal_lights`] for what each shows).
    pub fn signals(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.approaches.len() * 3);
        for &l in &self.approaches {
            out.extend_from_slice(&[
                self.signals.link_node[l as usize],
                self.edge_from[l as usize],
                self.signals.link_phase[l as usize] as u32,
            ]);
        }
        out
    }

    /// Junctions with signals now, as node ids.
    pub fn signal_nodes(&self) -> Vec<u32> {
        (0..self.city.network.node_count() as u32)
            .filter(|&n| self.signals.at(n).is_some())
            .collect()
    }

    /// What each approach of [`Sim::signals`] shows at `t_ms` on `day`, as
    /// shown with [`Sim::cars_at`] at the pace set by
    /// [`Sim::set_slow_motion`]: 0 green, 1 amber, 2 red.
    ///
    /// In slow motion every car runs on its own clock, so no single moment
    /// fits them all. Each junction is shown at the moment of the car
    /// closest to getting through it, so that car always obeys its light,
    /// and any approach where a car is held shows red (or amber) for it.
    /// A junction with no car near shows the clock slowed like the cars.
    pub fn signal_lights(&self, t_ms: f64, day: u32) -> Vec<u8> {
        let slow = self.slow as f64;
        let n = self.city.network.node_count();
        let mut reference: Vec<Option<(f32, u32, u64)>> = vec![None; n];
        let mut held: Vec<Option<lc_movement::Light>> = vec![None; self.city.network.edge_count()];
        for (drive, _, t) in self.replay(t_ms, day) {
            let Some(drive) = drive else { continue };
            for c in drive.cars_detailed(t, slow) {
                let node = self.signals.link_node[c.link as usize];
                if node == lc_movement::signals::NO_SIGNAL || c.last {
                    continue;
                }
                let r = &mut reference[node as usize];
                if r.is_none_or(|(p, j, _)| {
                    (c.progress, std::cmp::Reverse(c.journey)) > (p, std::cmp::Reverse(j))
                }) {
                    *r = Some((c.progress, c.journey, c.at));
                }
                if let Some(light) = self.held(&c) {
                    let h = &mut held[c.link as usize];
                    // Red wins over amber.
                    if *h != Some(lc_movement::Light::Red) {
                        *h = Some(light);
                    }
                }
            }
        }
        let fallback = (t_ms.max(0.0) / slow.max(1.0)) as u64;
        self.approaches
            .iter()
            .map(|&l| {
                let node = self.signals.link_node[l as usize];
                let light = held[l as usize].unwrap_or_else(|| {
                    let at = reference[node as usize].map_or(fallback, |r| r.2);
                    let plan = self.signals.at(node).expect("signalised");
                    plan.light(self.signals.link_phase[l as usize], at)
                });
                match light {
                    lc_movement::Light::Green => 0,
                    lc_movement::Light::Amber => 1,
                    lc_movement::Light::Red => 2,
                }
            })
            .collect()
    }

    /// Switches the traffic lights at junction `node` on if it has none,
    /// off if it has. Returns 1 if it has lights afterwards, 0 if not, and
    /// -1 if it cannot have any (fewer than three streets meet there).
    /// Recorded traffic no longer applies: run the day again, and call
    /// [`Sim::signals`] again.
    pub fn toggle_signal(&mut self, node: u32) -> i32 {
        if node as usize >= self.city.network.node_count() {
            return -1;
        }
        let on = self.signals.at(node).is_none();
        let now = self.city.set_signal(node, on);
        if on && !now {
            // Cannot hold lights: leave the junction as it was.
            self.city.signal_overrides.remove(&node);
            self.refresh_signals();
            return -1;
        }
        self.refresh();
        now as i32
    }

    /// People walking or cycling at `t_ms` (ms since midnight) during the
    /// last traffic day, [`PERSON_STRIDE`] floats each:
    /// `[x, y, dir_x, dir_y, mode, id, street]` with mode 0 walking,
    /// 1 cycling, and street the `STREET_*` kind of the street they are on.
    /// Empty before the first traffic day. People move at the pace set by
    /// [`Sim::set_slow_motion`].
    pub fn people_at(&self, t_ms: f64, day: u32) -> Vec<f32> {
        let mut out = Vec::new();
        let g = &self.city.network;
        for (_, foot, t) in self.replay(t_ms, day) {
            let Some(foot) = foot else { continue };
            for p in foot.slowed(t, self.slow as f64) {
                if !self.shown(p.trip) {
                    continue;
                }
                let mut frac = p.frac;
                if frac >= 1.0 && self.signals.at(p.to).is_some() {
                    // Waiting at the kerb for the walk signal.
                    let pos = self.city.network.positions();
                    let (a, b) = (pos[p.from as usize], pos[p.to as usize]);
                    let len = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-3);
                    let back = self.stop_back_m[p.to as usize] - WAIT_BEHIND_STOP_M;
                    frac = ((len - back) / len).max(0.0);
                }
                self.push_mover(&mut out, p.from, p.to, frac);
                let (mode, profile) = match p.mode {
                    FootMode::Walk => (0.0, Profile::Walk),
                    FootMode::Bike => (1.0, Profile::Bike),
                };
                let street = g
                    .find_edge(p.from, p.to, profile, None)
                    .map_or(STREET_LOCAL, |e| {
                        street_code(StreetKind::of_edge(g.edge(e)))
                    });
                out.extend_from_slice(&[mode, p.trip as f32, street as f32]);
            }
        }
        out
    }

    /// Transit vehicles in service at `t_ms` by their timetable,
    /// [`MOVER_STRIDE`] + 1 floats each: `[x, y, dir_x, dir_y, kind]` with
    /// kind 0 bus, 1 tram, 2 metro, 3 rail. At the pace set by
    /// [`Sim::set_slow_motion`], one trip in that many is shown running
    /// that many times slower, so lines keep their true number of
    /// vehicles.
    pub fn transit_at(&self, t_ms: f64) -> Vec<f32> {
        let tt = &self.city.timetable;
        let mut out = Vec::new();
        let slow = self.slow;
        // Every day runs the same timetable: yesterday's late trips are the
        // ones still under way a day later.
        let t = t_ms.max(0.0) as u64;
        let today = tt.vehicles_slowed(t, slow);
        let yesterday = tt.vehicles_slowed(t + DAY_MS, slow);
        for v in today.into_iter().chain(yesterday) {
            let route = &tt.routes[v.route as usize];
            let i = v.stop_index as usize;
            if let Some(bay) = v.bay {
                // Standing at the terminus, facing the way it will leave,
                // queued one behind the other.
                self.push_at_terminus(&mut out, route, tt, bay);
            } else {
                match route.path.get(i) {
                    // Along the streets between the stops, at the same share of
                    // the way as of the run time.
                    Some(hop) => self.push_along(&mut out, hop, v.fraction),
                    None => {
                        let a = tt.stops[route.stops[i] as usize].node;
                        let b =
                            tt.stops[route.stops[(i + 1).min(route.stops.len() - 1)] as usize].node;
                        self.push_mover(&mut out, a, b, v.fraction);
                    }
                }
            }
            out.push(match route.vehicle {
                Vehicle::Bus => 0.0,
                Vehicle::Tram => 1.0,
                Vehicle::Metro => 2.0,
                Vehicle::Rail => 3.0,
            });
        }
        out
    }

    /// Today's budget as JSON (money per day).
    pub fn budget_json(&self) -> String {
        let b = self.city.budget();
        format!(
            "{{\"income\":{:.2},\"spending\":{:.2},\"balance\":{:.2},\"treasury\":{:.2},\"austerity\":{:.3}}}",
            b.income(),
            b.spending(),
            b.balance(),
            self.city.treasury,
            self.city.austerity
        )
    }

    /// What holds the town back today, as JSON (see
    /// `lc_sim::limits::GrowthLimits`): each limit from 0 (binds hard) to
    /// 1 (no limit), whether firms are still coming, and the limit that
    /// holds the town back now.
    pub fn limits_json(&self) -> String {
        use lc_sim::limits::Limit;
        let l = self.city.growth_limits();
        let holding = match l.holding {
            Limit::Jobs => "jobs",
            Limit::SkilledWorkers => "skilled_workers",
            Limit::Services => "services",
            Limit::Traffic => "traffic",
            Limit::Money => "money",
        };
        format!(
            "{{\"jobs\":{:.3},\"skilled_workers\":{:.3},\"services\":{:.3},\"traffic\":{:.3},\"money\":{:.3},\"growing\":{},\"holding\":\"{}\"}}",
            l.jobs, l.skilled_workers, l.services, l.traffic, l.money, l.growing, holding
        )
    }

    /// The laid-out lot under (x, y), or -1 if none.
    pub fn lot_at(&self, x: f32, y: f32) -> i32 {
        self.city.land.parcel_at(x, y).map_or(-1, |p| p as i32)
    }

    /// Corners of lot `p` as [x0, y0, .. x3, y3]: front start, front end,
    /// back end, back start. Empty for an unknown lot.
    pub fn lot_outline(&self, p: u32) -> Vec<f32> {
        self.city
            .land
            .parcels
            .get(p as usize)
            .map(|l| l.corners().iter().flatten().copied().collect())
            .unwrap_or_default()
    }

    /// The lot inspector's report on lot `p` as JSON, or "" for an
    /// unknown lot: what a developer sees there today (see
    /// `lc_land::develop::Appraisal`). Money in yearly rent per m², or
    /// whole-project value and cost; uses keyed like `USES`.
    pub fn lot_report(&mut self, p: u32) -> String {
        let Some(a) = self.city.appraise_lot(p as usize) else {
            return String::new();
        };
        let per_use = |v: &[f32; 5]| {
            let parts: Vec<String> = USES
                .iter()
                .map(|u| format!("\"{}\":{:.2}", use_key(*u), v[u.index()]))
                .collect();
            format!("{{{}}}", parts.join(","))
        };
        let building = |b: &lc_land::Building| {
            format!(
                "\"floors\":{},\"footprint_m2\":{:.1},\"floor_m2\":{},\"parking\":{},\"home_m2\":{:.0}",
                b.floors,
                b.footprint_m2,
                per_use(&b.floor_m2),
                b.parking,
                b.home_m2
            )
        };
        let proposal = |p: &Option<lc_land::develop::Proposal>| match p {
            None => "null".to_string(),
            Some(p) => format!(
                "{{{},\"detached\":{},\"value\":{:.0},\"cost\":{:.0},\"margin\":{:.4}}}",
                building(&p.building),
                p.detached,
                p.value,
                p.cost,
                p.margin()
            ),
        };
        let standing = match &a.standing {
            None => "null".to_string(),
            Some(b) => format!("{{{},\"built_day\":{}}}", building(b), b.built_day),
        };
        let node = self.city.land.parcels[p as usize].node as usize;
        let park_rent =
            lc_land::develop::PARK_RENT * self.city.walk_parks().get(node).copied().unwrap_or(0.0);
        let service_rent = lc_land::develop::SERVICE_RENT
            * self.city.walk_services().get(node).copied().unwrap_or(0.0);
        let noise_db = self.city.noise_db().get(node).copied().unwrap_or(0.0);
        let noise_rent =
            lc_land::develop::NOISE_RENT_PER_DB * (noise_db - lc_land::develop::QUIET_DB).max(0.0);
        let public = self
            .city
            .land
            .public_use(p as usize)
            .map_or("null".to_string(), |k| format!("\"{}\"", k.name()));
        format!(
            "{{\"lot\":{p},\"verdict\":\"{}\",\"park_rent\":{park_rent:.1},\"service_rent\":{service_rent:.1},\"noise_db\":{noise_db:.1},\"noise_rent\":{noise_rent:.1},\"public\":{public},\"area_m2\":{:.1},\"rent\":{},\"scarcity\":{},\"required_margin\":{:.4},\"site_cost_share\":{:.4},\"pioneer\":{},\"rent_rise_needed\":{:.4},\"proposal\":{},\"standing\":{}}}",
            a.verdict.name(),
            a.area_m2,
            per_use(&a.rent),
            per_use(&a.scarcity),
            a.required_margin,
            a.site_cost_share,
            a.pioneer,
            a.rent_rise_needed,
            proposal(&a.proposal),
            standing
        )
    }

    /// Rebuilds the street between nodes `a` and `b` (both directions) as
    /// `kind`, one of the `STREET_*` constants. Returns false if no street
    /// joins them or the kind is unknown. Call [`Sim::streets`] again after.
    pub fn set_street(&mut self, a: u32, b: u32, kind: u32) -> bool {
        let Some(kind) = street_kind(kind) else {
            return false;
        };
        let ok = self.city.set_street(a, b, kind);
        self.refresh();
        ok
    }

    /// Current policy levers as JSON, keyed like [`Sim::set_policy`].
    pub fn policies_json(&self) -> String {
        let p = &self.city.policies;
        format!(
            "{{\"transit_fare\":{},\"parking_price\":{},\"fuel_tax_per_hour\":{},\"max_floors\":{},\"max_far\":{},\"max_lot_coverage\":{},\"parking_per_home\":{},\"parking_per_100m2_commercial\":{},\"building_tax_rate\":{},\"land_tax_rate\":{},\"income_tax_rate\":{}}}",
            p.transit_fare,
            p.parking_price,
            p.fuel_tax_per_hour,
            p.max_floors,
            p.max_far,
            p.max_lot_coverage,
            p.parking_per_home,
            p.parking_per_100m2_commercial,
            p.building_tax_rate,
            p.land_tax_rate,
            p.income_tax_rate
        )
    }

    /// Sets a policy lever by name. Returns false for an unknown name.
    /// Names match the fields of `lc_economy::Policies`.
    pub fn set_policy(&mut self, name: &str, value: f64) -> bool {
        let p = &mut self.city.policies;
        match name {
            "transit_fare" => p.transit_fare = value,
            "parking_price" => p.parking_price = value,
            "fuel_tax_per_hour" => p.fuel_tax_per_hour = value,
            "max_floors" => p.max_floors = value.clamp(1.0, 60.0) as u8,
            "max_far" => p.max_far = value as f32,
            "max_lot_coverage" => p.max_lot_coverage = value as f32,
            "parking_per_home" => p.parking_per_home = value as f32,
            "parking_per_100m2_commercial" => p.parking_per_100m2_commercial = value as f32,
            "building_tax_rate" => p.building_tax_rate = value as f32,
            "land_tax_rate" => p.land_tax_rate = value as f32,
            "income_tax_rate" => p.income_tax_rate = value as f32,
            _ => return false,
        }
        true
    }
}

impl Sim {
    /// [`Sim::load`], with the reason a save was refused.
    pub fn from_save(bytes: &[u8]) -> Result<Sim, lc_sim::save::LoadError> {
        lc_sim::save::load(bytes).map(Sim::wrap)
    }

    fn wrap(mut city: City) -> Sim {
        city.record_drives = true;
        let mut sim = Sim {
            city,
            edge_from: Vec::new(),
            signals: lc_movement::Signals::default(),
            approaches: Vec::new(),
            stop_back_m: Vec::new(),
            earlier: None,
            slow: 1,
        };
        sim.refresh();
        sim
    }

    /// The recorded days to show at `t_ms` on `day`, each with the time to
    /// look them up at: the day itself, and the day before at `t` plus a
    /// day, for trips that ran on past its midnight. `day` may be the last
    /// traffic day or the one before, while the next is worked out.
    #[allow(clippy::type_complexity)]
    fn replay(
        &self,
        t_ms: f64,
        day: u32,
    ) -> Vec<(
        Option<&lc_sim::RecordedDrive>,
        Option<&lc_sim::foot::RecordedFoot>,
        u64,
    )> {
        let t = t_ms.max(0.0) as u64;
        let mut out = Vec::new();
        let earlier = self.earlier.as_ref();
        if day == self.day() {
            out.push((
                self.city.last_drive.as_ref(),
                self.city.last_foot.as_ref(),
                t,
            ));
            if let Some(e) = earlier.filter(|e| e.day + 1 == day) {
                out.push((e.drive.as_ref(), e.foot.as_ref(), t + DAY_MS));
            }
        } else if let Some(e) = earlier.filter(|e| e.day == day) {
            out.push((e.drive.as_ref(), e.foot.as_ref(), t));
        }
        out
    }

    /// Recomputes per-edge lookups after the network changed.
    fn refresh(&mut self) {
        // The streets changed: recorded routes no longer fit them.
        self.earlier = None;
        let g = &self.city.network;
        self.edge_from = vec![0; g.edge_count()];
        for a in 0..g.node_count() as u32 {
            for i in g.edge_range(a) {
                self.edge_from[i] = a;
            }
        }
        // Half the widest carriageway meeting at each node (as the viewer
        // draws junctions), plus a 4 m crossing and half a drawn car.
        let mut radius = vec![0f32; g.node_count()];
        for (i, e) in g.edges().iter().enumerate() {
            let half = match StreetKind::of_edge(e) {
                StreetKind::CarFree => 3.0,
                StreetKind::Alley => 2.0,
                StreetKind::Local => 4.0,
                StreetKind::Avenue => 7.0,
                StreetKind::Expressway => 9.5,
                StreetKind::Removed => 0.0,
            };
            for n in [self.edge_from[i], e.to] {
                radius[n as usize] = radius[n as usize].max(half);
            }
        }
        self.stop_back_m = radius.iter().map(|r| r + STOP_BEYOND_JUNCTION_M).collect();
        self.refresh_signals();
    }

    fn refresh_signals(&mut self) {
        self.signals = self.city.signals();
        self.approaches = (0..self.city.network.edge_count() as u32)
            .filter(|&l| self.signals.link_node[l as usize] != lc_movement::signals::NO_SIGNAL)
            .collect();
    }

    /// The red or amber light a car shown at its own moment `c.at` faces
    /// at the end of its link, if any: it stops at the line (or is
    /// heading for it). Cars ending their trip on the link park first.
    fn held(&self, c: &lc_sim::CarAt) -> Option<lc_movement::Light> {
        if c.last {
            return None;
        }
        self.signals
            .link_light(c.link as usize, c.at)
            .filter(|&l| l != lc_movement::Light::Green)
    }

    /// A vehicle standing in `bay` at `route`'s first stop: at the stop for
    /// bay 0, each further bay one vehicle length (and a gap) behind,
    /// facing the way the route leaves.
    fn push_at_terminus(
        &self,
        out: &mut Vec<f32>,
        route: &lc_transit::Route,
        tt: &lc_transit::Timetable,
        bay: u32,
    ) {
        let pos = self.city.network.positions();
        let (a, b) = match route.path.first() {
            Some(hop) => (hop[0], hop[1]),
            None => (
                tt.stops[route.stops[0] as usize].node,
                tt.stops[route.stops[1] as usize].node,
            ),
        };
        let ([ax, ay], [bx, by]) = (pos[a as usize], pos[b as usize]);
        let len = (bx - ax).hypot(by - ay).max(1e-6);
        let (dx, dy) = ((bx - ax) / len, (by - ay) / len);
        // Vehicle length plus 3 m, as the viewer draws them.
        let spacing = match route.vehicle {
            Vehicle::Bus => 15.0,
            Vehicle::Tram => 35.0,
            Vehicle::Metro => 63.0,
            Vehicle::Rail => 83.0,
        };
        let back = bay as f32 * spacing;
        out.extend_from_slice(&[ax - dx * back, ay - dy * back, dx, dy]);
    }

    /// A vehicle `frac` of the way along `nodes` by length.
    fn push_along(&self, out: &mut Vec<f32>, nodes: &[u32], frac: f32) {
        let pos = self.city.network.positions();
        let seg = |w: &[u32]| {
            let (p, q) = (pos[w[0] as usize], pos[w[1] as usize]);
            (q[0] - p[0]).hypot(q[1] - p[1])
        };
        let total: f32 = nodes.windows(2).map(seg).sum();
        let mut left = frac.clamp(0.0, 1.0) * total;
        let last = nodes.len().saturating_sub(2);
        for (k, w) in nodes.windows(2).enumerate() {
            let len = seg(w);
            if left <= len || k == last {
                return self.push_mover(out, w[0], w[1], (left / len.max(1e-6)).min(1.0));
            }
            left -= len;
        }
    }

    fn push_mover(&self, out: &mut Vec<f32>, a: u32, b: u32, frac: f32) {
        let pos = self.city.network.positions();
        let ([ax, ay], [bx, by]) = (pos[a as usize], pos[b as usize]);
        let (dx, dy) = (bx - ax, by - ay);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        out.extend_from_slice(&[ax + dx * frac, ay + dy * frac, dx / len, dy / len]);
    }
}

fn street_code(kind: StreetKind) -> u32 {
    match kind {
        StreetKind::Removed => STREET_REMOVED,
        StreetKind::CarFree => STREET_CAR_FREE,
        StreetKind::Alley => STREET_ALLEY,
        StreetKind::Expressway => STREET_EXPRESSWAY,
        StreetKind::Avenue => STREET_AVENUE,
        StreetKind::Local => STREET_LOCAL,
    }
}

/// A use's key in JSON reports.
fn use_key(u: lc_land::Use) -> &'static str {
    match u {
        lc_land::Use::Housing => "housing",
        lc_land::Use::Retail => "retail",
        lc_land::Use::Office => "office",
        lc_land::Use::Workshop => "workshop",
        lc_land::Use::Civic => "civic",
    }
}

fn street_kind(kind: u32) -> Option<StreetKind> {
    Some(match kind {
        STREET_CAR_FREE => StreetKind::CarFree,
        STREET_ALLEY => StreetKind::Alley,
        STREET_LOCAL => StreetKind::Local,
        STREET_AVENUE => StreetKind::Avenue,
        STREET_EXPRESSWAY => StreetKind::Expressway,
        STREET_REMOVED => StreetKind::Removed,
        _ => return None,
    })
}

/// A line vehicle by its number from the viewer: 0 bus, 1 tram, 2 metro.
fn vehicle_of(n: u32) -> Option<Vehicle> {
    match n {
        0 => Some(Vehicle::Bus),
        1 => Some(Vehicle::Tram),
        2 => Some(Vehicle::Metro),
        _ => None,
    }
}

/// Hops joined into one run of nodes, each shared stop once.
fn join_hops<'a>(hops: impl Iterator<Item = &'a [u32]>, first: Option<u32>) -> Vec<u32> {
    let mut out: Vec<u32> = first.into_iter().collect();
    for hop in hops {
        out.extend_from_slice(&hop[1..]);
    }
    out
}

/// Every node route `r` passes, stops included, as strings for JSON.
fn route_path(r: &lc_transit::Route, tt: &lc_transit::Timetable) -> Vec<String> {
    let first = r.stops.first().map(|&s| tt.stops[s as usize].node);
    let nodes = if r.path.is_empty() {
        r.stops.iter().map(|&s| tt.stops[s as usize].node).collect()
    } else {
        join_hops(r.path.iter().map(|h| h.as_slice()), first)
    };
    nodes.iter().map(|n| n.to_string()).collect()
}

fn vehicle_name(v: Vehicle) -> &'static str {
    match v {
        Vehicle::Bus => "bus",
        Vehicle::Tram => "tram",
        Vehicle::Metro => "metro",
        Vehicle::Rail => "rail",
    }
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The movers at `t_ms` with everything `slow` times slower.
    fn cars(sim: &mut Sim, t_ms: f64, slow: f64) -> Vec<f32> {
        let day = sim.day();
        cars_on(sim, t_ms, slow, day)
    }
    fn cars_on(sim: &mut Sim, t_ms: f64, slow: f64, day: u32) -> Vec<f32> {
        sim.set_slow_motion(slow);
        sim.cars_at(t_ms, day)
    }
    fn people(sim: &mut Sim, t_ms: f64, slow: f64) -> Vec<f32> {
        let day = sim.day();
        people_on(sim, t_ms, slow, day)
    }
    fn people_on(sim: &mut Sim, t_ms: f64, slow: f64, day: u32) -> Vec<f32> {
        sim.set_slow_motion(slow);
        sim.people_at(t_ms, day)
    }
    fn transit(sim: &mut Sim, t_ms: f64, slow: f64) -> Vec<f32> {
        sim.set_slow_motion(slow);
        sim.transit_at(t_ms)
    }

    #[test]
    fn sandbox_starts_empty_with_streets_and_lines() {
        let sim = Sim::new(7);
        assert_eq!(sim.households(), 0);
        assert!(sim.buildings().is_empty());
        let pos = sim.node_positions();
        assert_eq!(pos.len(), 2 * 40 * 40);
        let streets = sim.streets();
        assert!(streets.len().is_multiple_of(STREET_STRIDE));
        // 40 x 40 grid: 2 * 40 * 39 two-way segments.
        assert_eq!(streets.len() / STREET_STRIDE, 2 * 40 * 39);
        let kinds: std::collections::BTreeSet<u32> =
            streets.chunks(STREET_STRIDE).map(|s| s[2]).collect();
        assert_eq!(kinds.len(), 4, "every street kind appears");
        let lines = sim.lines_json();
        assert!(lines.contains("\"Tram 1\"") && lines.contains("\"bus\""));
    }

    #[test]
    fn growing_builds_and_buildings_sit_on_nodes() {
        let mut sim = Sim::new(7);
        let mut arrived = 0;
        for _ in 0..10 {
            arrived += sim.grow_day();
        }
        // A few households move on again (retirees leaving), never many.
        let h = sim.households();
        assert!(arrived > 0 && h <= arrived && h as f64 >= 0.95 * arrived as f64);
        let b = sim.buildings();
        assert!(!b.is_empty() && b.len().is_multiple_of(BUILDING_STRIDE));
        for r in b.chunks(BUILDING_STRIDE) {
            // On a lot along a street: about 14 m wide, up to 48 m deep
            // (28 m but in a big block).
            let frontage = (r[2] - r[0]).hypot(r[3] - r[1]);
            assert!(
                (6.0..=25.0).contains(&frontage) && (8.0..=48.0).contains(&r[4]),
                "{r:?}"
            );
            assert!(r[5] <= frontage * r[4] * 1.001);
            assert!(r[6] >= 1.0);
            let floor: f32 = r[7..12].iter().sum();
            assert!(r[12] <= sim.day() as f32, "built on a past day");
            assert!(floor > 0.0 && floor <= r[5] * r[6] * 1.001);
            assert!((0.0..=1.0).contains(&r[13]) && (r[14] == 0.0 || r[14] == 1.0));
            assert_eq!(r[15], 0.0, "developers build none of the city's buildings");
            assert!(r[18] >= 0.0 && r[18].fract() == 0.0, "whole car spaces");
        }
        // A library on the first building's lot: its record says so.
        let (x, y) = (
            (b[0] + b[2]) / 2.0 + 0.01 * (b[1] - b[3]),
            (b[1] + b[3]) / 2.0 + 0.01 * (b[2] - b[0]),
        );
        assert!(sim.set_public_at(x, y, 3));
        let kinds: Vec<f32> = sim
            .buildings()
            .chunks(BUILDING_STRIDE)
            .map(|r| r[15])
            .collect();
        assert_eq!(kinds.iter().filter(|&&k| k == 3.0).count(), 1);
        assert!(kinds.iter().all(|&k| k == 0.0 || k == 3.0));
    }

    #[test]
    fn lot_inspector_reports_built_and_empty_lots() {
        let mut sim = Sim::new(7);
        for _ in 0..8 {
            sim.grow_day();
        }
        assert_eq!(sim.lot_at(-1e6, -1e6), -1);
        let land = &sim.city.land;
        let built = land.buildings[0].parcel;
        let empty = land
            .occupant
            .iter()
            .position(|o| o.is_none())
            .expect("an empty lot") as u32;
        for (lot, standing) in [(built, true), (empty, false)] {
            let c = sim.lot_outline(lot);
            assert_eq!(c.len(), 8);
            let (x, y) = ((c[0] + c[4]) / 2.0, (c[1] + c[5]) / 2.0);
            assert_eq!(sim.lot_at(x, y), lot as i32);
            let r = sim.lot_report(lot);
            assert!(
                r.starts_with(&format!("{{\"lot\":{lot},\"verdict\":")),
                "{r}"
            );
            assert_eq!(r.contains("\"standing\":null"), !standing, "{r}");
            let verdict = r.split('"').nth(5).unwrap();
            let ok: &[&str] = if standing {
                &["stays", "would_replace"]
            } else {
                &["would_build", "too_thin", "holds_out", "nothing_fits"]
            };
            assert!(ok.contains(&verdict), "{r}");
        }
        assert_eq!(sim.lot_report(u32::MAX), "");
    }

    #[test]
    fn lots_match_the_lot_under_a_point_and_say_what_the_city_keeps() {
        let mut sim = Sim::new(7);
        let lots = sim.lots();
        assert_eq!(lots.len() % LOT_STRIDE, 0);
        assert!(!lots.is_empty());
        // The middle of each lot record is that lot.
        let mid = |r: &[f32]| {
            let c = sim_corners(r);
            ((c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0)
        };
        let r = &lots[..LOT_STRIDE];
        let (x, y) = mid(r);
        let lot = sim.lot_at(x, y) as u32;
        assert_eq!(sim.lot_outline(lot)[..4], r[..4]);
        assert_eq!(r[7], 0.0);
        assert!(sim.set_public_at(x, y, 3));
        let after = sim.lots();
        let r = after
            .chunks(LOT_STRIDE)
            .find(|r| r[..4] == sim.lot_outline(lot)[..4])
            .expect("the lot is still there");
        assert_eq!(r[7], 3.0, "a library");
        assert_eq!(r[8], 1.0, "built on");
        // Painting park over it takes nothing down; asking for it lot by lot does.
        assert!(!sim.paint_park_at(x, y));
        assert_eq!(sim.public_at(x, y), 3);
        assert!(sim.set_park_at(x, y, true));
        assert_eq!(sim.public_at(x, y), 1);
        let forms = sim.public_forms();
        assert_eq!(forms.len(), 1 + PUBLICS.len());
        assert!(forms[0] > 0.0 && forms[0] <= 1.0);
        assert_eq!(forms[1], 0.0, "a park has no storeys");
    }

    /// Corners of a [`Sim::lots`] record, as [`lc_land::Parcel::corners`].
    fn sim_corners(r: &[f32]) -> [[f32; 2]; 4] {
        let (p, q, d) = ([r[0], r[1]], [r[2], r[3]], r[4]);
        let len = (q[0] - p[0]).hypot(q[1] - p[1]);
        let (nx, ny) = (-(q[1] - p[1]) / len * d, (q[0] - p[0]) / len * d);
        [p, q, [q[0] + nx, q[1] + ny], [p[0] + nx, p[1] + ny]]
    }

    #[test]
    fn stations_go_beside_the_street_pointed_at_and_never_overlap() {
        let mut sim = Sim::blank(3);
        // A 100 m street has room for one bus station on each side.
        assert!(sim.draw_shape(0, &[0.0, 0.0, 100.0, 0.0], 1));
        let site = sim.station_site(0, 60.0, -10.0);
        assert_eq!(site.len(), 13);
        assert_eq!(site[4], 1.0, "fits");
        assert_eq!(sim.place_station_at(0, 60.0, -10.0), 0);
        assert_eq!(
            sim.station_site(0, 60.0, -10.0)[4],
            0.0,
            "no room left beside the first"
        );
        assert_eq!(sim.place_station_at(1, 60.0, -10.0), -1);
        assert_eq!(sim.place_station_at(1, 60.0, 10.0), 1, "across the street");
        let json = sim.stations_json();
        assert!(
            json.contains("\"dir\":[1,0]") && json.contains("\"outline\":["),
            "{json}"
        );
        assert!(sim.station_site(0, 60.0, 90.0).is_empty(), "no street near");
    }

    #[test]
    fn signals_show_and_switch() {
        let mut sim = Sim::new(7);
        for _ in 0..10 {
            sim.grow_day();
        }
        sim.traffic_day();
        let approaches = sim.signals();
        let nodes = sim.signal_nodes();
        assert!(!nodes.is_empty() && approaches.len().is_multiple_of(3));
        assert!(approaches.len() / 3 >= 3 * nodes.len());
        let pos = sim.node_positions();
        let mut stopped = 0;
        for m in 0..120 {
            let t = 7.5 * 3.6e6 + m as f64 * 7_000.0;
            let lights = sim.signal_lights(t, sim.day());
            assert_eq!(lights.len(), approaches.len() / 3);
            // At real pace everyone shares one clock: the two phases of a
            // junction are never open together.
            for &n in &nodes {
                let open: std::collections::BTreeSet<u32> = approaches
                    .chunks(3)
                    .zip(&lights)
                    .filter(|(a, &l)| a[0] == n && l != 2)
                    .map(|(a, _)| a[2])
                    .collect();
                assert!(open.len() <= 1, "junction {n} open both ways at {t}");
            }
            // Nobody is shown in a junction box on the approach facing red.
            let cars = sim.cars_at(t, sim.day());
            for c in cars.chunks(CAR_STRIDE) {
                for (a, &l) in approaches.chunks(3).zip(&lights) {
                    if l != 2 {
                        continue;
                    }
                    let (n, f) = (a[0] as usize, a[1] as usize);
                    let (nx, ny) = (pos[2 * n], pos[2 * n + 1]);
                    let (fx, fy) = (pos[2 * f], pos[2 * f + 1]);
                    let len = (nx - fx).hypot(ny - fy);
                    let (dx, dy) = ((nx - fx) / len, (ny - fy) / len);
                    // On this approach (heading its way, on its line)...
                    let (rx, ry) = (c[0] - fx, c[1] - fy);
                    let along = rx * dx + ry * dy;
                    let off = (rx * dy - ry * dx).abs();
                    if (c[2] * dx + c[3] * dy) < 0.99 || off > 0.5 || along < 0.0 {
                        continue;
                    }
                    if along > len - 20.0 && along <= len - 10.0 {
                        stopped += 1;
                    }
                    // ...and not past the stop line unless it ends its
                    // trip there.
                    assert!(
                        along <= len - 10.0 || along >= len - 0.01,
                        "car in the crossing at {t}: {c:?}"
                    );
                }
            }
        }
        assert!(stopped > 0, "some cars wait at red lights");
        // Switching a junction off and on again.
        let n = nodes[0];
        assert_eq!(sim.toggle_signal(n), 0);
        assert_eq!(sim.signal_nodes().len(), nodes.len() - 1);
        assert_eq!(sim.toggle_signal(n), 1);
        assert_eq!(sim.signal_nodes(), nodes);
        // A street's middle cannot hold lights.
        let corner = (0..pos.len() as u32 / 2)
            .find(|n| !nodes.contains(n))
            .unwrap();
        let before = sim.signal_nodes();
        if sim.toggle_signal(corner) == -1 {
            assert_eq!(sim.signal_nodes(), before);
        }
    }

    #[test]
    fn traffic_day_fills_link_volumes() {
        let mut sim = Sim::new(7);
        for _ in 0..10 {
            sim.grow_day();
        }
        assert!(sim.link_volume().is_empty());
        let stats = sim.traffic_day();
        assert!(stats.contains("\"congestion_index\""));
        let vol = sim.link_volume();
        let streets = sim.streets();
        assert!(streets
            .chunks(STREET_STRIDE)
            .any(|s| vol[s[3] as usize] > 0));
    }

    #[test]
    fn replay_places_cars_and_trams_on_the_map() {
        let mut sim = Sim::new(7);
        for _ in 0..10 {
            sim.grow_day();
        }
        assert!(cars(&mut sim, 8.0 * 3.6e6, 1.0).is_empty());
        sim.traffic_day();
        let max = 39.0 * 100.0;
        let on_map = |v: &[f32], stride: usize| {
            v.chunks(stride).all(|c| {
                (0.0..=max).contains(&c[0])
                    && (0.0..=max).contains(&c[1])
                    && ((c[2] * c[2] + c[3] * c[3]).sqrt() - 1.0).abs() < 1e-3
            })
        };
        // The morning peak (any minute 7 to 9 am) has more cars than 3 am.
        // A young town is compact and mostly walks, so few drive at once.
        let peak = (0..120)
            .map(|m| cars(&mut sim, 7.0 * 3.6e6 + m as f64 * 60_000.0, 1.0))
            .max_by_key(|c| c.len())
            .unwrap();
        let night = cars(&mut sim, 3.0 * 3.6e6, 1.0);
        assert!(
            !peak.is_empty() && peak.len() > night.len(),
            "{} vs {}",
            peak.len(),
            night.len()
        );
        assert!(on_map(&peak, CAR_STRIDE));
        let walkers = people(&mut sim, 8.0 * 3.6e6, 1.0);
        assert!(!walkers.is_empty() && on_map(&walkers, PERSON_STRIDE));
        // Everyone is on a street people may use: never an expressway.
        assert!(walkers.chunks(PERSON_STRIDE).all(|p| {
            let k = p[PERSON_STRIDE - 1] as u32;
            k == STREET_LOCAL || k == STREET_AVENUE || k == STREET_CAR_FREE || k == STREET_ALLEY
        }));
        assert!(people(&mut sim, 3.0 * 3.6e6, 1.0).len() < walkers.len());
        // Slow motion shows as many people and cars as really are about:
        // trips last 5 times as long, but only one in 5 is shown.
        // Every 5 minutes from 07:00 to 20:00 at 5x: with one trip in 5
        // shown, the few cars of this small town still give a fair sample
        // (at 30x the handful shown made the count a matter of luck).
        let times = (0..156).map(|q| 7.0 * 3.6e6 + q as f64 * 300_000.0);
        let (mut real, mut slowed) = ([0.0; 2], [0.0; 2]);
        for t in times {
            real[0] += people(&mut sim, t, 1.0).len() as f64 / PERSON_STRIDE as f64;
            real[1] += cars(&mut sim, t, 1.0).len() as f64 / CAR_STRIDE as f64;
            let p = people(&mut sim, t, 5.0).len() / PERSON_STRIDE;
            assert!(
                p as u32 <= sim.people(),
                "{p} on foot of {} people",
                sim.people()
            );
            slowed[0] += p as f64;
            slowed[1] += cars(&mut sim, t, 5.0).len() as f64 / CAR_STRIDE as f64;
        }
        for (what, real, slowed) in [("people", real[0], slowed[0]), ("cars", real[1], slowed[1])] {
            let ratio = slowed / real;
            assert!(
                (0.6..1.6).contains(&ratio),
                "{what}: {slowed} shown, {real} real"
            );
        }
        let running = transit(&mut sim, 8.0 * 3.6e6, 1.0);
        assert!(!running.is_empty() && on_map(&running, MOVER_STRIDE + 1));
        assert!(
            transit(&mut sim, 2.0 * 3.6e6, 1.0).is_empty(),
            "no service at 2 am"
        );
        // Slowed, lines keep about as many vehicles as really run (once the
        // first slowed trips of the morning are all under way).
        let slowed = transit(&mut sim, 18.0 * 3.6e6, 30.0).len() as f32;
        let real = transit(&mut sim, 18.0 * 3.6e6, 1.0).len() as f32;
        assert!(
            slowed > 0.5 * real && slowed < 1.5 * real,
            "{slowed} vs {real}"
        );
    }

    #[test]
    fn policies_set_by_name() {
        let mut sim = Sim::new(1);
        assert!(sim.set_policy("transit_fare", 3.5));
        assert_eq!(sim.city.policies.transit_fare, 3.5);
        assert!(!sim.set_policy("zoning", 1.0));
    }

    #[test]
    fn street_tool_rebuilds_streets() {
        let mut sim = Sim::new(3);
        let find = |sim: &Sim, a: u32, b: u32| {
            sim.streets()
                .chunks(STREET_STRIDE)
                .find(|s| (s[0], s[1]) == (a.min(b), a.max(b)))
                .map(|s| s[2])
        };
        let (a, b) = (5 * 40 + 20, 6 * 40 + 20);
        assert_eq!(find(&sim, a, b), Some(STREET_AVENUE));
        assert!(sim.set_street(b, a, STREET_REMOVED));
        assert_eq!(find(&sim, a, b), Some(STREET_REMOVED));
        assert!(sim.set_street(a, b, STREET_CAR_FREE));
        assert_eq!(find(&sim, a, b), Some(STREET_CAR_FREE));
        assert!(sim.set_street(a, b, STREET_ALLEY));
        assert_eq!(find(&sim, a, b), Some(STREET_ALLEY));
        assert!(!sim.set_street(a, b, 99));
        assert!(!sim.set_street(0, 1599, STREET_LOCAL));
    }

    #[test]
    fn policies_round_trip_through_json() {
        let mut sim = Sim::new(1);
        sim.set_policy("max_floors", 12.0);
        let json = sim.policies_json();
        assert!(json.contains("\"max_floors\":12") && json.contains("\"transit_fare\":2"));
    }

    #[test]
    fn curved_roads_from_the_viewer() {
        let mut sim = Sim::blank(4);
        assert!(sim.draw_shape(SHAPE_CIRCLE, &[0.0, 0.0, 120.0], STREET_LOCAL));
        let ring_nodes = sim.node_positions().len() / 2;
        assert!(ring_nodes >= 20, "{ring_nodes} nodes round the ring");
        assert!(sim.draw_shape(
            SHAPE_BEND,
            &[-300.0, 0.0, -200.0, 150.0, -120.0, 0.0],
            STREET_AVENUE
        ));
        assert!(sim.draw_shape(
            SHAPE_FREEFORM,
            &[0.0, -300.0, 80.0, -200.0, 0.0, -120.0],
            STREET_CAR_FREE
        ));
        assert!(sim.draw_shape(SHAPE_STRAIGHT, &[300.0, 0.0, 400.0, 0.0], STREET_LOCAL));
        assert!(
            !sim.draw_shape(SHAPE_CIRCLE, &[0.0, 0.0, 2.0], STREET_LOCAL),
            "too small"
        );
        assert!(
            !sim.draw_shape(SHAPE_BEND, &[0.0, 0.0], STREET_LOCAL),
            "too few points"
        );
        assert!(!sim.draw_shape(9, &[0.0, 0.0, 1.0, 1.0], STREET_LOCAL));
        assert!(!sim.draw_shape(SHAPE_CIRCLE, &[0.0, 0.0, 50.0], STREET_REMOVED));
        assert!(sim.undo());
    }

    #[test]
    fn blank_map_editing_end_to_end() {
        let mut sim = Sim::blank(9);
        assert!(sim.editable() && sim.streets().is_empty());
        for i in 0..=8 {
            let v = i as f32 * 100.0;
            assert!(sim.draw_street(0.0, v, 800.0, v, STREET_LOCAL));
            assert!(sim.draw_street(v, 0.0, v, 800.0, STREET_LOCAL));
        }
        assert!(
            !sim.draw_street(0.0, 0.0, 3.0, 3.0, STREET_LOCAL),
            "both ends snap to one node"
        );
        assert!(!sim.draw_street(0.0, 0.0, 50.0, 50.0, STREET_REMOVED));
        assert_eq!(sim.node_positions().len(), 2 * 81);
        let a = sim.nearest_node(0.0, 400.0, 5.0);
        let b = sim.nearest_node(800.0, 400.0, 5.0);
        assert!(a >= 0 && b >= 0);
        assert_eq!(sim.nearest_node(5000.0, 5000.0, 50.0), -1);
        assert!(
            !sim.add_line(1, vec![a as u32, b as u32], 5),
            "no station yet"
        );
        assert_eq!(sim.place_station(1, a as u32), 0);
        assert!(sim.stations_json().contains("\"vehicle\":\"tram\""));
        assert!(sim.add_line(1, vec![a as u32, b as u32], 5));
        assert!(!sim.add_line(7, vec![a as u32, b as u32], 5));
        assert!(sim.drawn_lines_json().contains("\"Tram 1\""));
        for _ in 0..10 {
            sim.grow_day();
        }
        assert!(sim.households() > 0);
        sim.traffic_day();
        // Some car is on the road at some point in the day if any drove.
        let driving = (0..96).any(|q| !cars(&mut sim, q as f64 * 15.0 * 60_000.0, 1.0).is_empty());
        assert!(driving || sim.link_volume().iter().all(|&v| v == 0));
        // Editing after a traffic day drops the stale replay.
        assert!(sim.draw_street(0.0, 900.0, 800.0, 900.0, STREET_AVENUE));
        assert!(cars(&mut sim, 8.0 * 3.6e6, 1.0).is_empty() && sim.link_volume().is_empty());
        assert!(sim.undo() && sim.undo());
        assert!(sim.drawn_lines_json() == "[]");
        assert!(!sim.remove_line(0));
    }

    /// Movers at a time and pace, as the helpers above give them.
    type Movers = fn(&mut Sim, f64, f64) -> Vec<f32>;

    /// Mean speed on screen, metres per second of clock, of the movers
    /// `at` returns: each one followed over 4 clock seconds, by its id, or
    /// without one (buses and trams) by the nearest one 4 seconds on.
    fn speed_on_screen(
        sim: &mut Sim,
        slow: f64,
        stride: usize,
        id: Option<usize>,
        at: Movers,
    ) -> f64 {
        const DT: f64 = 4000.0;
        let (mut dist, mut n) = (0.0, 0);
        for q in 0..360 {
            let t = 7.0 * 3.6e6 + q as f64 * 120_000.0;
            let (a, b) = (at(sim, t, slow), at(sim, t + DT, slow));
            for m in a.chunks(stride) {
                let d = b
                    .chunks(stride)
                    .filter(|o| id.is_none_or(|i| o[i] == m[i]))
                    .map(|o| ((o[0] - m[0]).hypot(o[1] - m[1])) as f64)
                    .fold(f64::INFINITY, f64::min);
                if d < 300.0 {
                    dist += d;
                    n += 1;
                }
            }
        }
        assert!(n > 20, "too few movers to measure ({n})");
        dist / n as f64 / (DT / 1000.0)
    }

    #[test]
    fn every_mode_slows_by_the_same_factor() {
        let mut sim = Sim::new(7);
        for _ in 0..10 {
            sim.grow_day();
        }
        sim.traffic_day();
        let modes: [(&str, usize, Option<usize>, Movers); 3] = [
            ("cars", CAR_STRIDE, Some(CAR_STRIDE - 1), cars),
            ("people", PERSON_STRIDE, Some(PERSON_STRIDE - 1), people),
            ("buses and trams", MOVER_STRIDE + 1, None, transit),
        ];
        let mut real = Vec::new();
        for (name, stride, id, at) in modes {
            let fast = speed_on_screen(&mut sim, 1.0, stride, id, at);
            let slowed = speed_on_screen(&mut sim, 5.0, stride, id, at);
            let factor = fast / slowed;
            assert!(
                (4.0..6.0).contains(&factor),
                "{name} slowed {factor:.2}× instead of 5×"
            );
            real.push(fast);
        }
        // Cars outpace people at any pace, as on real streets.
        assert!(
            real[0] > 2.0 * real[1],
            "cars {:.1} m/s, people {:.1} m/s",
            real[0],
            real[1]
        );
    }

    #[test]
    fn buses_run_and_show_along_the_streets_between_stops() {
        let mut sim = Sim::blank(9);
        sim.set_slow_motion(1.0);
        for i in 0..=3 {
            let v = i as f32 * 100.0;
            assert!(sim.draw_street(0.0, v, 300.0, v, STREET_LOCAL));
            assert!(sim.draw_street(v, 0.0, v, 300.0, STREET_LOCAL));
        }
        // Opposite corners of the whole grid: 424 m across, 600 m by road.
        let a = sim.nearest_node(0.0, 0.0, 5.0) as u32;
        let b = sim.nearest_node(300.0, 300.0, 5.0) as u32;
        let preview = sim.line_path(0, vec![a, b]);
        assert_eq!(preview.len(), 7, "six blocks along the streets");
        assert!(sim.place_station(0, a) >= 0);
        assert!(sim.add_line(0, vec![a, b], 5));
        let lines = sim.lines_json();
        let want = preview
            .iter()
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert!(lines.contains(&format!("\"path\":[{want}]")), "{lines}");
        assert!(lines.contains(&format!("\"nodes\":[{a},{b}]")));
        // Every bus in service is on a street (x or y a multiple of 100),
        // never cutting across a block.
        let mut seen = 0;
        for q in 0..600 {
            let t = 5.0 * 3.6e6 + q as f64 * 1_000.0;
            for v in sim.transit_at(t).chunks(MOVER_STRIDE + 1) {
                let on = |c: f32| (c / 100.0 - (c / 100.0).round()).abs() < 1e-3;
                assert!(on(v[0]) || on(v[1]), "bus off the street at {v:?}");
                seen += 1;
            }
        }
        assert!(seen > 100);
    }

    #[test]
    fn the_day_before_runs_on_past_midnight() {
        let mut sim = Sim::new(7);
        for _ in 0..10 {
            sim.grow_day();
        }
        sim.live_day();
        let before = sim.day();
        let h = 3.6e6;
        // Slowed down, the evening's trips are still under way after midnight.
        let late_people = people_on(&mut sim, 24.5 * h, 30.0, before);
        let late_cars = cars_on(&mut sim, 24.5 * h, 30.0, before);
        assert!(!late_people.is_empty() || !late_cars.is_empty());
        let evening = people_on(&mut sim, 21.0 * h, 30.0, before);
        sim.live_day();
        let today = sim.day();
        assert_eq!(today, before + 1);
        // The day before can still be shown until the viewer's clock gets
        // to midnight, exactly as it was.
        assert_eq!(people_on(&mut sim, 21.0 * h, 30.0, before), evening);
        // Its late trips carry on into the new day.
        assert!(people_on(&mut sim, 0.5 * h, 30.0, today).len() >= late_people.len());
        assert!(cars_on(&mut sim, 0.5 * h, 30.0, today).len() >= late_cars.len());
        // Older days are gone.
        assert!(people_on(&mut sim, 12.0 * h, 1.0, before - 1).is_empty());
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }

    #[test]
    fn saved_sim_loads_and_replays_the_same_day() {
        let mut sim = Sim::demo_land(4, 2);
        for _ in 0..5 {
            sim.grow_day();
        }
        sim.live_day();
        sim.set_policy("transit_fare", 4.0);
        let bytes = sim.save("{\"name\":\"Test\"}");
        assert_eq!(Sim::save_label(&bytes).unwrap(), "{\"name\":\"Test\"}");
        let mut loaded = Sim::from_save(&bytes).expect("loads");
        assert_eq!(loaded.day(), sim.day());
        assert_eq!(loaded.households(), sim.households());
        assert_eq!(loaded.buildings(), sim.buildings());
        assert_eq!(loaded.streets(), sim.streets());
        assert_eq!(loaded.terrain_ground(), sim.terrain_ground());
        assert_eq!(loaded.policies_json(), sim.policies_json());
        assert_eq!(loaded.signals(), sim.signals());
        assert!(loaded.editable());
        // Today's traffic is not saved: it is planned again to be shown.
        let t = 8.0 * 3.6e6;
        assert!(loaded.today_json().is_empty());
        assert!(cars(&mut loaded, t, 1.0).is_empty());
        // The day's numbers as they were; the trips planned again from
        // what drivers have learned since, so a few differ.
        let replayed: String = loaded.replay_today();
        assert!(
            replayed.starts_with(&sim.today_json()[..sim.today_json().find("\"trips\"").unwrap()])
        );
        assert!(!cars(&mut loaded, t, 1.0).is_empty());
        // A small town: at any one moment nobody may be out on foot, but
        // someone is over the morning.
        assert!((14..=20)
            .any(|half_hour| { !people(&mut loaded, half_hour as f64 * 1.8e6, 1.0).is_empty() }));
        assert_eq!(loaded.transit_at(t), sim.transit_at(t));
        // And tomorrow is the same day in both.
        assert_eq!(loaded.live_day(), sim.live_day());
        assert_eq!(loaded.buildings(), sim.buildings());
        // Growth alone moves on to a day whose traffic is not worked out.
        loaded.grow_day();
        assert!(loaded.today_json().is_empty());
    }

    #[test]
    fn layout_round_trips_through_the_bindings() {
        let sim = Sim::demo_land(6, 1);
        let json = sim.layout_json("Hilltop").unwrap();
        let built = Sim::from_layout(&json).unwrap();
        assert_eq!(built.streets(), sim.streets());
        assert_eq!(built.terrain_ground(), sim.terrain_ground());
        assert_eq!(built.drawn_lines_json(), sim.drawn_lines_json());
        assert!(Sim::new(1).layout_json("Grid").is_err());
    }

    #[test]
    fn graded_ground_is_twice_as_fine_and_follows_the_streets() {
        let mut sim = Sim::blank_land(3, 2);
        let info = sim.terrain_info();
        let ground = sim.graded_ground();
        let (nx, ny) = (ground[3] as usize, ground[4] as usize);
        assert_eq!(ground[2], info[2] / 2.0);
        assert_eq!(nx, 2 * (info[3] as usize - 1) + 1);
        assert_eq!(ground.len(), 5 + 2 * nx * ny);
        assert!(
            ground[5 + nx * ny..].iter().any(|&w| w > 0.0),
            "the water is there"
        );
        assert!(Sim::new(1).graded_ground().is_empty());
        // A street graded into the hills changes the ground near it only.
        let before = sim.graded_heights();
        assert!(sim.draw_street(2000.0, 2000.0, 2600.0, 2300.0, STREET_AVENUE));
        let after = sim.graded_heights();
        let (ox, oy, c) = (ground[0], ground[1], ground[2]);
        let mut moved = 0;
        for (v, (p, q)) in before.iter().zip(&after).enumerate() {
            if p == q {
                continue;
            }
            moved += 1;
            let (x, y) = (ox + (v % nx) as f32 * c, oy + (v / nx) as f32 * c);
            assert!(
                (1900.0..=2700.0).contains(&x) && (1900.0..=2400.0).contains(&y),
                "the ground moved at ({x}, {y}), away from the street"
            );
        }
        assert!(moved > 0, "the street is graded into the ground");
    }

    #[test]
    fn junk_is_not_a_save() {
        assert!(matches!(
            Sim::from_save(b"not a city"),
            Err(lc_sim::save::LoadError::NotASave)
        ));
    }
}
