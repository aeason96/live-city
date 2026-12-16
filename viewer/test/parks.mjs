// Checks where a park's heart goes (`viewer/src/parkHeart.ts`): a pond or
// clearing, with its shore path and benches, always lies wholly inside
// the park, never over the lots beside it. Runs the TypeScript source
// directly (Node 22.18+ strips types): node viewer/test/parks.mjs
import assert from "node:assert/strict";
import { heartSpot, outsideCircle } from "../src/parkHeart.ts";

const box = (x0, y0, x1, y1) => (p) => p[0] >= x0 && p[0] <= x1 && p[1] >= y0 && p[1] <= y1;
const any = (...fs) => (p) => fs.some((f) => f(p));
/** Whether the circle round `c` of radius `r` lies in `inside` (sampled finely). */
const within = (inside, c, r) => {
  for (let k = 0; k < 360; k++) {
    const a = (k * Math.PI) / 180;
    for (const s of [0.25, 0.5, 0.75, 1]) if (!inside([c[0] + s * r * Math.cos(a), c[1] + s * r * Math.sin(a)])) return false;
  }
  return true;
};
const RIM = { pond: 3.9, clearing: 1.5 };

// A row of three 15 m lots 12 m deep and a big lawn behind the last: the middle of
// the row is too narrow for a pond, so it goes where there is room.
const park = any(box(0, 0, 45, 12), box(30, 12, 90, 90));
const lots = [[7.5, 6], [22.5, 6], [37.5, 6], [60, 50]];
const spot = heartSpot(lots, [22.5, 6], park, 3 + Math.sqrt(5000) / 12);
assert.ok(spot?.pond, "a big park gets a pond");
assert.ok(within(park, spot.centre, spot.radius + RIM.pond), `the pond at ${spot.centre} r ${spot.radius} stays in the park`);
assert.deepEqual(spot.centre, [60, 50], "on the roomy lot");

// One narrow lot: no pond fits, a smaller clearing does.
const narrow = box(0, 0, 9, 30);
const small = heartSpot([[4.5, 15]], [4.5, 15], narrow, 8);
assert.ok(small && !small.pond, "a clearing, not a pond");
assert.ok(small.radius < 3.5 && within(narrow, small.centre, small.radius + RIM.clearing), "a clearing that fits");

// Too thin for anything.
assert.equal(heartSpot([[1, 15]], [1, 15], box(0, 0, 2, 30), 0), undefined);

// Random rectangles of park: the heart never reaches out of them.
let seed = 11;
const rnd = () => ((seed = (seed * 1103515245 + 12345) % 2 ** 31) / 2 ** 31);
for (let k = 0; k < 200; k++) {
  const parts = Array.from({ length: 1 + Math.floor(rnd() * 4) }, () => {
    const [x, y] = [rnd() * 60, rnd() * 60];
    return [x, y, x + 8 + rnd() * 40, y + 8 + rnd() * 40];
  });
  const inside = any(...parts.map((b) => box(...b)));
  const centres = parts.map(([x0, y0, x1, y1]) => [(x0 + x1) / 2, (y0 + y1) / 2]);
  const s = heartSpot(centres, centres[0], inside, rnd() < 0.5 ? 9 : 0);
  if (s) assert.ok(within(inside, s.centre, s.radius + (s.pond ? RIM.pond : RIM.clearing) - 0.3), `case ${k}`);
}

// Paths stop at the shore, also one passing straight through the pond.
assert.deepEqual(outsideCircle([[-10, 0], [10, 0]], [0, 0], 5), [[[-10, 0], [-5, 0]], [[5, 0], [10, 0]]]);
assert.deepEqual(outsideCircle([[-10, 0], [0, 0]], [0, 0], 5), [[[-10, 0], [-5, 0]]]);
assert.deepEqual(outsideCircle([[-10, 8], [10, 8]], [0, 0], 5), [[[-10, 8], [10, 8]]]);
assert.deepEqual(outsideCircle([[-1, 0], [1, 0]], [0, 0], 5), []);
console.log("parks ok");
