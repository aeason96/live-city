// Checks the day/night cycle the viewer draws: the sun rises in the east,
// is due south at solar noon, sets in the west; the sky is dark and city
// lights are on at night and off in daylight; homes are lit in the
// evening and offices during the working day. Runs the TypeScript source
// directly (Node 22.18+ strips types):  node viewer/test/daylight.mjs
import assert from "node:assert/strict";
import { daylight, occupancy, sunDirection, sunElevation, sunriseSunset, SOLAR_NOON_H } from "../src/daylight.ts";

const [rise, set] = sunriseSunset();
assert.ok(rise > 5 && rise < 6.5, `sunrise ${rise.toFixed(2)} h is early morning`);
assert.ok(set > 18.5 && set < 20, `sunset ${set.toFixed(2)} h is early evening`);
assert.ok(Math.abs(sunElevation(rise)) < 0.01 && Math.abs(sunElevation(set)) < 0.01, "sun on the horizon at sunrise and sunset");

// Scene axes: x east, z south.
const [ex, , ez] = sunDirection(rise + 0.5);
assert.ok(ex > 0.5, "the sun rises in the east");
const [wx] = sunDirection(set - 0.5);
assert.ok(wx < -0.5, "and sets in the west");
const [nx, ny, nz] = sunDirection(SOLAR_NOON_H);
assert.ok(Math.abs(nx) < 1e-9 && nz > 0 && ny > 0.8, "due south and high at solar noon");
assert.ok(ez > -0.5, "a spring or late-summer sunrise is roughly east");
for (let h = 0; h < 24; h += 0.25) {
  const d = sunDirection(h);
  assert.ok(Math.abs(Math.hypot(...d) - 1) < 1e-9, "unit vector");
  // Highest at solar noon.
  assert.ok(sunElevation(h) <= sunElevation(SOLAR_NOON_H) + 1e-9);
}

const at = (h) => daylight(h * 3600);
const noon = at(12.5);
const midnight = at(0);
assert.equal(noon.night, 0, "no city lights at noon");
assert.equal(midnight.night, 1, "city lights on at midnight");
assert.ok(midnight.stars > 0.9 && noon.stars === 0, "stars only at night");
const brightness = (c) => c[0] + c[1] + c[2];
assert.ok(brightness(midnight.horizon) < 0.3 * brightness(noon.horizon), "night sky is dark");
assert.ok(midnight.keyIntensity < 0.25 * noon.keyIntensity, "moonlight is much dimmer than sunlight");
assert.ok(noon.key[1] > 0.8 && midnight.key[1] > 0.5, "light comes from above, sun by day and moon by night");
// Dusk: the sun is red and low, lights are coming on.
const dusk = at(set);
assert.ok(dusk.night > 0.2 && dusk.night < 0.9, "lights coming on at sunset");
assert.ok(dusk.keyColor[0] > dusk.keyColor[2] + 0.3, "sunset light is warm");
assert.ok(dusk.key[1] > 0.1, "shadows never run across the whole town");
// Lights stay on through the night and come off after dawn.
for (let h = 22; h <= 28; h += 0.5) assert.ok(at(h).night > 0.95, `dark at ${h % 24} h`);
for (let h = rise + 1.5; h <= set - 1; h += 0.5) assert.equal(at(h).night, 0, `light at ${h.toFixed(1)} h`);
// Continuous through the day: no jumps in light between minutes.
for (let s = 0; s < 86400; s += 60) {
  const [a, b] = [daylight(s), daylight(s + 60)];
  assert.ok(Math.abs(a.night - b.night) < 0.05 && Math.abs(brightness(a.horizon) - brightness(b.horizon)) < 0.1, `smooth at ${s} s`);
}
// The clock wraps: 24 h is midnight again.
assert.deepEqual(daylight(86400).horizon, midnight.horizon);

// Lit windows follow who is in.
const o = (h) => occupancy(h);
assert.ok(o(20).home > 2 * o(13).home, "homes lit in the evening, empty by day");
assert.ok(o(20).home > 3 * o(3).home, "most homes dark in the small hours");
assert.ok(o(11).work > 3 * o(23).work, "offices lit in the working day");
assert.ok(o(14).shop > 2 * o(4).shop, "shops lit while open");
for (let h = 0; h < 24; h += 0.5) for (const v of Object.values(o(h))) assert.ok(v >= 0 && v <= 1);

console.log(`daylight ok: sunrise ${rise.toFixed(2)} h, sunset ${set.toFixed(2)} h`);
