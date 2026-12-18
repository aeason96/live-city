// The limit readout (what holds the town back): the simulation names
// services for a drawn town with no schools, libraries or clinics, and the
// viewer words it. Build first with viewer/scripts/build-wasm.sh nodejs.
// node viewer/test/limits.mjs
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { LIMITS, limitChip } from "../src/limits.ts";

const require = createRequire(import.meta.url);
const { Sim } = require("../pkg-node/lc_wasm.js");

// A 1.2 km grid of local streets on a blank map, grown 12 days.
const town = Sim.blank(7);
for (let i = 0; i <= 6; i++) {
  const v = i * 200;
  assert.ok(town.draw_street(0, v, 1200, v, 1));
  assert.ok(town.draw_street(v, 0, v, 1200, 1));
}
for (let d = 0; d < 12; d++) town.grow_day();
assert.ok(town.people() > 0, "people move in");
const l = JSON.parse(town.limits_json());
for (const { key } of LIMITS) assert.ok(l[key] >= 0 && l[key] <= 1, `${key} is a share: ${l[key]}`);
assert.equal(l.holding, "services", `a town without schools is held back by services: ${JSON.stringify(l)}`);
assert.ok(l.services < 0.1, "no home is served");
assert.equal(l.money, 1, "a new town pays its way");

// The chip: growing towns say so and name the next limit; others name it.
const held = limitChip({ ...l, growing: false });
assert.equal(held.text, "Services");
assert.equal(held.trend, "down");
assert.match(held.title, /school/);
const growing = limitChip({ ...l, growing: true });
assert.equal(growing.text, "Growing");
assert.match(growing.title, /Next limit: services/);
assert.equal(limitChip({ ...l, holding: "traffic", growing: false }).text, "Traffic");

console.log("limits ok:", JSON.stringify(l));
