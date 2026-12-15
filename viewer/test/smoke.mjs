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
assert.equal(sim.households(), arrived);
const buildings = sim.buildings();
assert.ok(buildings instanceof Float32Array && buildings.length > 0);

const t1 = performance.now();
const stats = JSON.parse(sim.traffic_day());
const trafficMs = performance.now() - t1;
assert.ok(stats.trips > 0 && stats.congestion_index >= 1.0);
assert.ok(sim.link_volume().some((v) => v > 0));

const peakCars = sim.cars_at(8 * 3.6e6);
assert.ok(peakCars.length > 0 && peakCars.length % 4 === 0, "cars on the road at 8 am");
assert.ok(sim.transit_at(8 * 3.6e6).length > 0, "trams and buses running at 8 am");

const lines = JSON.parse(sim.lines_json());
// Each frequency line runs as one route per direction.
assert.deepEqual([...new Set(lines.map((l) => l.name))], ["Tram 1", "Tram 2", "Bus 10"]);
assert.ok(sim.set_policy("transit_fare", 3));
assert.ok(!sim.set_policy("zoning", 1));
JSON.parse(sim.budget_json());

console.log(
  `ok: ${sim.households()} households, ${buildings.length / 9} buildings, ` +
    `10 growth days in ${growMs.toFixed(0)} ms, traffic day in ${trafficMs.toFixed(0)} ms ` +
    `(${stats.trips} trips, congestion ${stats.congestion_index})`,
);
