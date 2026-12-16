//! Layout files: the part of a city a player (or an agent) lays out, as
//! readable JSON. The land, the streets, stations, lines, traffic lights
//! and policies, and nothing that grows: no buildings, no people. A
//! layout builds a city on day 0, which then grows like any other.
//!
//! Agents use layouts to make new maps and scenarios: write the JSON by
//! hand (roads can be given as shapes to draw, stops as points), build it
//! with [`build`] or `live-city layout <file>`, and run it. The viewer
//! downloads the layout of the city on screen and opens layout files.
//!
//! ```json
//! {
//!   "format": "live-city-layout",
//!   "version": 1,
//!   "name": "Two streets and a tram",
//!   "seed": 7,
//!   "land": { "landform": "RiverValley" },
//!   "roads": [
//!     { "kind": "Avenue", "shape": "straight", "from": [2000, 3000], "to": [4000, 3000] },
//!     { "kind": "Local", "shape": "bend", "from": [3000, 2000], "control": [3000, 3000], "to": [3600, 3800] },
//!     { "kind": "Local", "shape": "freeform", "points": [[2000, 2500], [2600, 2700], [3200, 2600]] },
//!     { "kind": "CarFree", "shape": "circle", "centre": [3000, 3000], "radius": 400 }
//!   ],
//!   "stations": [{ "at": [2000, 3000], "vehicle": "Tram" }],
//!   "lines": [{ "name": "Tram 1", "vehicle": "Tram", "stops": [[2000, 3000], [4000, 3000]], "headway_min": 6 }],
//!   "policies": { "transit_fare": 1.5, "max_floors": 12 },
//!   "signals": { "12": false }
//! }
//! ```
//!
//! Fields:
//!
//! - `land`: absent or `null` for flat land with no terrain grid (the
//!   classic blank map); otherwise generated land, as the viewer makes it:
//!   `landform` is one of `Flat`, `Hills`, `RiverValley`, `Lakes`,
//!   `Highlands`, `Coast`; `seed` defaults to the city's seed, and
//!   `origin` / `size_m` / `cell_m` to the viewer's map (land from -1,000 m
//!   to 6,000 m round the 5 km square it shows, on a 25 m grid).
//! - `nodes` and `streets`: the street map exactly, as exported from a
//!   city. Nodes are `[x, y]` in metres (x east, y north); a street is
//!   `[node, node, kind]`, kind one of `Local`, `Avenue`, `Expressway`,
//!   `CarFree`, `Alley`, `Removed`.
//! - `roads`: roads to draw after `streets`, as the player draws them
//!   (crossings become junctions, ends snap to nearby streets). `shape` is
//!   `straight` (`from`, `to`), `bend` (`from`, `control`, `to`),
//!   `freeform` (`points`) or `circle` (`centre`, `radius`).
//! - `stations` and line `stops`: a node id, or an `[x, y]` point that
//!   means the nearest junction within 30 m. `vehicle` is `Bus`, `Tram`
//!   or `Metro`. Lines start at a station for their vehicle; buses and
//!   trams follow the streets between stops.
//! - `policies`: any of the levers in `lc_economy::Policies`; missing ones
//!   keep their defaults.
//! - `signals`: junctions (by node id) whose lights are switched on
//!   (`true`) or off (`false`) against the default.
//! - `base_jobs`: export jobs the town grows around (default 3,000, as
//!   on the viewer's maps).

use crate::{City, LineSpec, Shape, StreetKind, StreetMap, Terrain};
use lc_economy::Policies;
use lc_network::terrain::{Landform, TerrainSource};
use lc_network::NodeId;
use lc_transit::Vehicle;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Value of `format` in every layout file.
pub const FORMAT: &str = "live-city-layout";
/// Version of the layout format this build writes and reads.
pub const LAYOUT_VERSION: u32 = 1;

/// The viewer's map: the 5 km square it shows (`MAP_SIDE_M`), with land
/// running on 1 km beyond it on every side (`MAP_MARGIN_M`), on a 25 m
/// grid. Generated land covers `MAP_SIZE_M` square from `MAP_ORIGIN_M`.
pub const MAP_SIDE_M: f32 = 5_000.0;
pub const MAP_MARGIN_M: f32 = 1_000.0;
pub const MAP_ORIGIN_M: f32 = -MAP_MARGIN_M;
pub const MAP_SIZE_M: f32 = MAP_SIDE_M + 2.0 * MAP_MARGIN_M;
pub const MAP_CELL_M: f32 = 25.0;
/// Export jobs a layout's town grows around unless it says otherwise.
pub const BASE_JOBS: u32 = 3_000;
/// How far a point may be from the junction it means, metres.
pub const SNAP_M: f32 = 30.0;

/// A whole layout file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default = "format")]
    pub format: String,
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub land: Option<Land>,
    #[serde(default = "base_jobs")]
    pub base_jobs: u32,
    #[serde(default)]
    pub nodes: Vec<[f32; 2]>,
    #[serde(default)]
    pub streets: Vec<(NodeId, NodeId, StreetKind)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roads: Vec<Road>,
    #[serde(default)]
    pub stations: Vec<StationAt>,
    #[serde(default)]
    pub lines: Vec<Line>,
    #[serde(default)]
    pub policies: Policies,
    #[serde(default)]
    pub signals: BTreeMap<NodeId, bool>,
}

fn format() -> String {
    FORMAT.to_string()
}
fn version() -> u32 {
    LAYOUT_VERSION
}
fn base_jobs() -> u32 {
    BASE_JOBS
}

/// Generated land.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Land {
    pub landform: Landform,
    /// Defaults to the city's seed.
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default = "origin")]
    pub origin: [f32; 2],
    #[serde(default = "size")]
    pub size_m: f32,
    #[serde(default = "cell")]
    pub cell_m: f32,
}

fn origin() -> [f32; 2] {
    [MAP_ORIGIN_M, MAP_ORIGIN_M]
}
fn size() -> f32 {
    MAP_SIZE_M
}
fn cell() -> f32 {
    MAP_CELL_M
}

/// A road to draw.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Road {
    pub kind: StreetKind,
    #[serde(flatten)]
    pub shape: RoadShape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum RoadShape {
    Straight {
        from: [f32; 2],
        to: [f32; 2],
    },
    Bend {
        from: [f32; 2],
        control: [f32; 2],
        to: [f32; 2],
    },
    Freeform {
        points: Vec<[f32; 2]>,
    },
    Circle {
        centre: [f32; 2],
        radius: f32,
    },
}

impl RoadShape {
    fn shape(&self) -> Shape {
        match self.clone() {
            RoadShape::Straight { from, to } => Shape::Straight { from, to },
            RoadShape::Bend { from, control, to } => Shape::Bend { from, control, to },
            RoadShape::Freeform { points } => Shape::Freeform(points),
            RoadShape::Circle { centre, radius } => Shape::Circle { centre, radius },
        }
    }
}

/// A node, by id or by where it is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NodeRef {
    Id(NodeId),
    At([f32; 2]),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StationAt {
    #[serde(alias = "node")]
    pub at: NodeRef,
    pub vehicle: Vehicle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    #[serde(default)]
    pub name: String,
    pub vehicle: Vehicle,
    pub stops: Vec<NodeRef>,
    pub headway_min: u32,
}

/// The layout of `city`: what was laid out, not what grew. Fails for a
/// city without a street map (the classic grid town).
pub fn of(city: &City, name: &str) -> Result<Layout, String> {
    let map = city
        .street_map
        .as_ref()
        .ok_or("this city has no editable street map")?;
    let land = match &city.terrain {
        None => None,
        Some(t) => {
            let TerrainSource { seed, landform, .. } = t
                .source
                .ok_or("this city's land was made by hand, not generated")?;
            Some(Land {
                landform,
                seed: Some(seed),
                origin: t.origin,
                size_m: (t.nx - 1) as f32 * t.cell_m,
                cell_m: t.cell_m,
            })
        }
    };
    Ok(Layout {
        format: format(),
        version: LAYOUT_VERSION,
        name: name.to_string(),
        seed: city.seed,
        land,
        base_jobs: city.base_jobs,
        nodes: map.nodes.clone(),
        streets: map.streets.iter().map(|s| (s.a, s.b, s.kind)).collect(),
        roads: Vec::new(),
        stations: city
            .stations
            .iter()
            .map(|s| StationAt {
                at: NodeRef::Id(s.node),
                vehicle: s.vehicle,
            })
            .collect(),
        lines: city
            .lines
            .iter()
            .map(|l| Line {
                name: l.name.clone(),
                vehicle: l.vehicle,
                stops: l.stops.iter().map(|&s| NodeRef::Id(s)).collect(),
                headway_min: l.headway_min,
            })
            .collect(),
        policies: city.policies.clone(),
        signals: city.signal_overrides.clone(),
    })
}

/// [`of`] as JSON, one field per line and one node, street, station or
/// line per line, so a layout reads (and diffs) line by line.
pub fn to_json(city: &City, name: &str) -> Result<String, String> {
    of(city, name).map(|l| write_json(&l))
}

/// A layout as JSON laid out like [`to_json`].
pub fn write_json(l: &Layout) -> String {
    fn one<T: Serialize>(v: &T) -> String {
        serde_json::to_string(v).expect("layout fields serialize")
    }
    fn list<T: Serialize>(items: &[T]) -> String {
        if items.is_empty() {
            return "[]".into();
        }
        let rows: Vec<String> = items.iter().map(|i| format!("    {}", one(i))).collect();
        format!("[\n{}\n  ]", rows.join(",\n"))
    }
    // Field by field, so numbers keep their own short form (an f32
    // through serde_json::Value would print as a long f64).
    let mut fields = vec![
        ("format", one(&l.format)),
        ("version", one(&l.version)),
        ("name", one(&l.name)),
        ("seed", one(&l.seed)),
        ("land", one(&l.land)),
        ("base_jobs", one(&l.base_jobs)),
        ("policies", one(&l.policies)),
        ("signals", one(&l.signals)),
        ("stations", list(&l.stations)),
        ("lines", list(&l.lines)),
        ("nodes", list(&l.nodes)),
        ("streets", list(&l.streets)),
    ];
    if !l.roads.is_empty() {
        fields.push(("roads", list(&l.roads)));
    }
    let body: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("  \"{k}\": {v}"))
        .collect();
    format!("{{\n{}\n}}\n", body.join(",\n"))
}

/// Reads a layout from JSON.
pub fn parse(json: &str) -> Result<Layout, String> {
    let layout: Layout =
        serde_json::from_str(json).map_err(|e| format!("not a layout file: {e}"))?;
    if layout.format != FORMAT {
        return Err(format!("not a layout file (format is {:?})", layout.format));
    }
    if layout.version != LAYOUT_VERSION {
        return Err(format!(
            "layout format {} is not one this version reads ({LAYOUT_VERSION})",
            layout.version
        ));
    }
    Ok(layout)
}

/// Builds the city a layout describes, on day 0. Every road, station and
/// line must work; the error says which did not.
pub fn build(layout: &Layout) -> Result<City, String> {
    let mut city = match &layout.land {
        None => City::blank(layout.seed, layout.base_jobs),
        Some(l) => City::blank_on(
            layout.seed,
            layout.base_jobs,
            Terrain::generate(
                l.seed.unwrap_or(layout.seed),
                l.landform,
                l.origin,
                l.size_m,
                l.cell_m,
            ),
        ),
    };
    let n = layout.nodes.len() as NodeId;
    if let Some(&(a, b, _)) = layout.streets.iter().find(|s| s.0 >= n || s.1 >= n) {
        return Err(format!("street {a}-{b} names a node beyond the {n} listed"));
    }
    city.street_map = Some(StreetMap {
        nodes: layout.nodes.clone(),
        streets: layout
            .streets
            .iter()
            .map(|&(a, b, kind)| lc_network::streetmap::Street { a, b, kind })
            .collect(),
    });
    city.rebuild_network();
    for (i, road) in layout.roads.iter().enumerate() {
        if city.draw_shape(&road.shape.shape(), road.kind).is_empty() {
            return Err(format!("road {i} ({:?}) could not be drawn", road.shape));
        }
    }
    let node = |city: &City, r: NodeRef| -> Result<NodeId, String> {
        match r {
            NodeRef::Id(id) if (id as usize) < city.network.node_count() => Ok(id),
            NodeRef::Id(id) => Err(format!("there is no node {id}")),
            NodeRef::At(p) => city
                .street_map
                .as_ref()
                .and_then(|m| m.nearest_node(p, SNAP_M))
                .ok_or(format!("no junction within {SNAP_M} m of {p:?}")),
        }
    };
    for s in &layout.stations {
        let at = node(&city, s.at)?;
        if city.station_at(at, s.vehicle).is_none() && city.place_station(at, s.vehicle).is_none() {
            return Err(format!(
                "a {:?} station cannot stand at node {at}",
                s.vehicle
            ));
        }
    }
    for (i, l) in layout.lines.iter().enumerate() {
        let stops = l
            .stops
            .iter()
            .map(|&r| node(&city, r))
            .collect::<Result<Vec<_>, _>>()?;
        let name = if l.name.is_empty() {
            format!("{:?} {}", l.vehicle, i + 1)
        } else {
            l.name.clone()
        };
        let ok = city.add_line(LineSpec {
            name: name.clone(),
            vehicle: l.vehicle,
            stops,
            headway_min: l.headway_min,
        });
        if !ok {
            return Err(format!(
                "line {name:?} cannot run: it must start at a {:?} station and reach every stop along the streets",
                l.vehicle
            ));
        }
    }
    city.policies = layout.policies.clone();
    city.signal_overrides = layout.signals.clone();
    // A layout is a finished plan, not a run of edits: its lots are cut
    // once for all of it, whatever order its roads are listed in.
    city.laid_out = None;
    city.lay_out_lots();
    // A fresh city: nothing to undo.
    city.history.clear();
    Ok(city)
}

/// [`parse`] then [`build`].
pub fn build_json(json: &str) -> Result<City, String> {
    build(&parse(json)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_town_layout_round_trips() {
        let town = crate::demo::demo_town(9, Landform::Lakes, 6_000.0, 1_000.0);
        let json = to_json(&town, "Lakeside").unwrap();
        let mut built = build_json(&json).expect("builds");
        assert_eq!(built.terrain, town.terrain);
        assert_eq!(built.street_map, town.street_map);
        assert_eq!(built.stations, town.stations);
        assert_eq!(built.lines, town.lines);
        assert_eq!(built.network.edge_count(), town.network.edge_count());
        assert_eq!(built.land.parcels.len(), town.land.parcels.len());
        assert_eq!(built.timetable.routes.len(), town.timetable.routes.len());
        // The same layout again from the built city: nothing was lost.
        assert_eq!(to_json(&built, "Lakeside").unwrap(), json);
        for _ in 0..3 {
            built.grow_day(0.1);
        }
        assert!(built.population.household_count() > 0);
    }

    #[test]
    fn hand_written_layout_draws_roads_and_finds_stops_by_point() {
        let json = r#"{
            "format": "live-city-layout", "version": 1, "seed": 3,
            "roads": [
                { "kind": "Avenue", "shape": "straight", "from": [0, 0], "to": [1200, 0] },
                { "kind": "Local", "shape": "straight", "from": [600, -400], "to": [600, 400] },
                { "kind": "Local", "shape": "circle", "centre": [600, 0], "radius": 250 }
            ],
            "stations": [{ "at": [0, 0], "vehicle": "Tram" }],
            "lines": [{ "vehicle": "Tram", "stops": [[0, 0], [1200, 3]], "headway_min": 5 }],
            "policies": { "transit_fare": 0.5 }
        }"#;
        let city = build_json(json).expect("builds");
        assert!(city.terrain.is_none());
        assert_eq!(city.lines.len(), 1);
        assert_eq!(city.lines[0].name, "Tram 1");
        assert_eq!(city.policies.transit_fare, 0.5);
        assert_eq!(city.policies.max_floors, Policies::default().max_floors);
        assert!(!city.can_undo());
    }

    #[test]
    fn every_example_layout_builds() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/layouts");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "json") {
                let json = std::fs::read_to_string(&path).unwrap();
                build_json(&json).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                n += 1;
            }
        }
        assert!(n > 0, "no example layouts in docs/layouts");
    }

    #[test]
    fn mistakes_are_explained() {
        let bad_line = r#"{ "format": "live-city-layout", "version": 1,
            "roads": [{ "kind": "Local", "shape": "straight", "from": [0, 0], "to": [500, 0] }],
            "lines": [{ "vehicle": "Bus", "stops": [[0, 0], [500, 0]], "headway_min": 10 }] }"#;
        assert!(build_json(bad_line)
            .unwrap_err()
            .contains("must start at a Bus station"));
        let far = r#"{ "format": "live-city-layout", "version": 1,
            "roads": [{ "kind": "Local", "shape": "straight", "from": [0, 0], "to": [500, 0] }],
            "stations": [{ "at": [250, 300], "vehicle": "Bus" }] }"#;
        assert!(build_json(far).unwrap_err().contains("no junction within"));
        assert!(build_json(r#"{ "format": "a-save", "version": 1 }"#)
            .unwrap_err()
            .contains("not a layout"));
        assert!(build_json("[1, 2]").is_err());
    }
}
