// Runs the WebAssembly build of the simulation under Node and checks that a
// sandbox town grows and drives a day of traffic. Build first with
//   viewer/scripts/build-wasm.sh nodejs
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { Sim } = require("../pkg-node/lc_wasm.js");

const sim = new Sim(7);
assert.equal(sim.households(), 0);
assert.equal(sim.node_positions().length, 2 * 40 * 40);
assert.ok(sim.streets() instanceof Uint32Array);

const t0 = performance.now();
let arrived = 0;
for (let d = 0; d < 10; d++) arrived += sim.grow_day();
const growMs = performance.now() - t0;
assert.ok(arrived > 0, "people move in");
// A few households move on again (a widow, retirees leaving), never many.
assert.ok(sim.households() <= arrived && sim.households() >= 0.95 * arrived, `${sim.households()} of ${arrived}`);
const buildings = sim.buildings();
assert.ok(buildings instanceof Float32Array && buildings.length > 0 && buildings.length % 18 === 0);
// The lot inspector: the first building's lot, found by a point on it.
{
  const [x0, y0, x1, y1] = buildings;
  const lot = sim.lot_at((x0 + x1) / 2 + 0.01 * (y0 - y1), (y0 + y1) / 2 + 0.01 * (x1 - x0));
  assert.ok(lot >= 0, "a lot under the first building's front");
  assert.equal(sim.lot_outline(lot).length, 8);
  const report = JSON.parse(sim.lot_report(lot));
  assert.ok(["stays", "would_replace"].includes(report.verdict), report.verdict);
  assert.ok(report.standing.floors > 0 && report.rent.housing > 0);
  assert.equal(sim.lot_at(-1e6, -1e6), -1);
}

const t1 = performance.now();
const stats = JSON.parse(sim.traffic_day());
const trafficMs = performance.now() - t1;
assert.ok(stats.trips > 0 && stats.congestion_index >= 1.0);
assert.ok(sim.link_volume().some((v) => v > 0));

// A young town mostly walks: look for cars at any minute of the morning peak.
let peakCars = new Float32Array();
for (let m = 0; m < 120; m++) {
  const cars = sim.cars_at(7 * 3.6e6 + m * 60000, sim.day());
  if (cars.length > peakCars.length) peakCars = cars;
}
assert.ok(peakCars.length > 0 && peakCars.length % 5 === 0, "cars on the road between 7 and 9 am");
assert.ok(sim.transit_at(8 * 3.6e6).length > 0, "trams and buses running at 8 am");
// Traffic lights: [node, from, phase] per signalised approach, one light
// state each.
const approaches = sim.signals();
assert.ok(approaches.length > 0 && approaches.length % 3 === 0, "avenue junctions have lights");
const lights = sim.signal_lights(8 * 3.6e6, sim.day());
assert.equal(lights.length, approaches.length / 3);
assert.ok(lights.every((l) => l <= 2) && lights.some((l) => l === 2), "some lights are red");
const walkers = sim.people_at(8 * 3.6e6, sim.day());
assert.ok(walkers.length > 0 && walkers.length % 7 === 0, "people walking and cycling at 8 am");

const lines = JSON.parse(sim.lines_json());
// Each frequency line runs as one route per direction.
assert.deepEqual([...new Set(lines.map((l) => l.name))], ["Tram 1", "Tram 2", "Bus 10"]);
assert.ok(sim.set_policy("transit_fare", 3));
assert.ok(!sim.set_policy("zoning", 1));
JSON.parse(sim.budget_json());

// A blank map: draw a small grid and a tram, then grow.
const blank = Sim.blank(3);
for (let i = 0; i <= 6; i++) {
  const v = i * 100;
  assert.ok(blank.draw_street(0, v, 600, v, 1));
  assert.ok(blank.draw_street(v, 0, v, 600, 1));
}
assert.equal(blank.node_positions().length, 2 * 49);
const west = blank.nearest_node(0, 300, 5);
const east = blank.nearest_node(600, 300, 5);
assert.ok(!blank.add_line(1, new Uint32Array([west, east]), 5), "lines start at a station");
assert.equal(blank.place_station(1, west), 0);
const [station] = JSON.parse(blank.stations_json());
assert.deepEqual([station.node, station.vehicle, station.outline.length], [west, "tram", 8]);
assert.ok(blank.add_line(1, new Uint32Array([west, east]), 5));
for (let d = 0; d < 5; d++) blank.grow_day();
assert.ok(blank.households() > 0, "people move into the drawn town");
assert.ok(blank.undo() && blank.can_undo());
// Curves: a ring road round the grid and a bend off it.
const nodesBefore = blank.node_positions().length;
assert.ok(blank.draw_shape(3, new Float32Array([300, 300, 450]), 1), "a circle");
assert.ok(blank.draw_shape(1, new Float32Array([750, 300, 900, 300, 900, 450]), 2), "a curve");
assert.ok(blank.node_positions().length > nodesBefore + 2 * 30, "curves become many short streets");
assert.ok(!blank.draw_shape(3, new Float32Array([0, 0, 1]), 1), "too small a circle");
blank.grow_day();

// Park on open ground: exact shapes, sent as triangles (last corner twice).
{
  const field = Sim.blank(3);
  assert.ok(field.draw_street(0, 0, 200, 0, 1));
  assert.ok(field.lot_at(100, 150) < 0, "open ground behind the lots");
  assert.ok(field.paint_park_at(100, 150));
  assert.ok(field.is_park_at(100, 150) && field.public_at(100, 150) === 1);
  const parks = field.parks();
  assert.ok(parks.length > 0 && parks.length % 9 === 0);
  let area = 0;
  for (let i = 0; i < parks.length; i += 9) {
    assert.equal(parks[i + 8], 1, "open ground");
    assert.deepEqual([parks[i + 6], parks[i + 7]], [parks[i + 4], parks[i + 5]], "a triangle");
    const [ax, ay, bx, by, cx, cy] = parks.slice(i, i + 6);
    area += Math.abs((bx - ax) * (cy - ay) - (cx - ax) * (by - ay)) / 2;
  }
  assert.ok(Math.abs(area - Math.PI * 64) < 0.05 * Math.PI * 64, `a round brush of radius 8 m: ${area.toFixed(0)} m²`);
  assert.ok(!field.paint_park_at(100, 150), "painting it again changes nothing");
  assert.ok(field.set_park_at(100, 150, false) && field.parks().length === 0);
}

// Generated land: a river valley. Streets that cross the river become
// bridges, nodes carry heights, and nothing is built in the water.
const valley = Sim.blank_land(7, 2);
const info = valley.terrain_info();
assert.equal(info.length, 5);
assert.equal(valley.terrain_ground().length, info[3] * info[4]);
assert.ok(valley.terrain_water().some((d) => d > 1), "a river runs through");
assert.equal(Sim.blank(1).terrain_info().length, 0, "a plain blank map is flat");
for (let i = 0; i <= 20; i++) {
  const v = 1000 + i * 200;
  assert.ok(valley.draw_street(1000, v, 5000, v, 1));
}
assert.equal(valley.node_heights().length, valley.node_positions().length / 2);
assert.equal(valley.street_bridges().length, valley.streets().length / 4);
// The ground as graded to those streets, for the viewer to draw as it is.
const graded = valley.graded_ground();
assert.equal(graded.length, 5 + 2 * graded[3] * graded[4]);
assert.equal(valley.graded_heights().length, graded[3] * graded[4]);
assert.ok(valley.street_bridges().some((b) => b === 1), "streets across the river are bridges");
for (let d = 0; d < 5; d++) valley.grow_day();
assert.ok(valley.households() > 0, "people move into the valley");

// A generated demo town on lakes: editable streets, lines, and growth.
const lakeTown = Sim.demo_land(5, 3);
assert.ok(lakeTown.editable());
assert.ok(lakeTown.streets().length / 4 > 300, "the town has streets");
assert.ok(JSON.parse(lakeTown.drawn_lines_json()).length >= 2, "and trams or buses");
assert.ok(!lakeTown.can_undo(), "the ready-made town is not undoable");
for (let d = 0; d < 3; d++) lakeTown.grow_day();
assert.ok(lakeTown.households() > 0, "people move into the lakeside town");

// Save and load: the lakeside town comes back as it was, and grows on
// the same way as the one never saved, even after re-planning today.
lakeTown.live_day();
const t2 = performance.now();
const saved = lakeTown.save(JSON.stringify({ name: "Lakeside" }));
const saveMs = performance.now() - t2;
assert.ok(saved instanceof Uint8Array);
assert.equal(JSON.parse(Sim.save_label(saved)).name, "Lakeside");
const reloaded = Sim.load(saved);
assert.equal(reloaded.day(), lakeTown.day());
assert.deepEqual(reloaded.buildings(), lakeTown.buildings());
// Saves keep no trips: today's are planned again to be shown.
assert.equal(reloaded.cars_at(8 * 3.6e6, reloaded.day()).length, 0);
assert.ok(JSON.parse(reloaded.replay_today()).trips > 0);
assert.ok(reloaded.cars_at(8 * 3.6e6, reloaded.day()).length > 0, "cars again after planning the day");
assert.equal(reloaded.live_day(), lakeTown.live_day());
assert.deepEqual(reloaded.buildings(), lakeTown.buildings());
assert.throws(() => Sim.load(new Uint8Array([1, 2, 3])), /not a Live City save/);
console.log(`save: ${(saved.length / 1e6).toFixed(2)} MB in ${saveMs.toFixed(0)} ms (format ${Sim.save_version()})`);

console.log(
  `ok: ${sim.households()} households, ${buildings.length / 18} buildings, ` +
    `10 growth days in ${growMs.toFixed(0)} ms, traffic day in ${trafficMs.toFixed(0)} ms ` +
    `(${stats.trips} trips, congestion ${stats.congestion_index})`,
);
