// Checks the placement previews' lot lookup and station rules against the
// simulation's (`Land::parcel_at`, `City::station_fits`). Runs the
// TypeScript source directly (Node 22.18+ strips types):
// node viewer/test/placement.mjs
import assert from "node:assert/strict";
import { LOT_STRIDE, inQuad, lotAt, lotInfo } from "../src/placement.ts";

// Two lots on one street running east: 20 m wide and 30 m deep, reaching
// north (left of the front). Then one facing west on the far side.
const lots = new Float32Array([
  0, 0, 20, 0, 30, 600, 0, 0, 0,
  20, 0, 40, 0, 30, 600, 1, 3, 1,
  100, 50, 100, 30, 25, 500, 0, 1, 1,
]);
assert.equal(lots.length / LOT_STRIDE, 3);
assert.equal(lotAt(lots, [10, 15])?.index, 0, "inside the first lot");
assert.equal(lotAt(lots, [10, -1]), undefined, "the street in front is no lot");
assert.equal(lotAt(lots, [10, 31]), undefined, "past the back");
const second = lotAt(lots, [30, 29]);
assert.equal(second?.index, 1);
assert.equal(second.public, 3, "a library");
assert.ok(second.lane, "an alley lot");
assert.ok(second.built && !lotAt(lots, [10, 15]).built, "built on, and empty");
// Front (100, 50) -> (100, 30) runs south: its left is east.
assert.equal(lotAt(lots, [110, 40])?.index, 2);
assert.equal(lotAt(lots, [90, 40]), undefined, "the right of the front is no lot");
const c = lotInfo(lots, 2).corners;
assert.deepEqual(c, [[100, 50], [100, 30], [125, 30], [125, 50]]);

// Random lots: a point is in a lot exactly when it is inside its corners.
let seed = 7;
const rnd = () => ((seed = (seed * 1103515245 + 12345) % 2 ** 31) / 2 ** 31);
const many = new Float32Array(LOT_STRIDE * 50);
for (let i = 0; i < 50; i++) {
  const a = rnd() * 2 * Math.PI;
  const [x, y, w] = [i * 100, (i % 7) * 100, 8 + 20 * rnd()];
  many.set([x, y, x + w * Math.cos(a), y + w * Math.sin(a), 10 + 30 * rnd(), 0, 0, 0, 0], i * LOT_STRIDE);
}
for (let k = 0; k < 3000; k++) {
  const p = [rnd() * 5000 - 50, rnd() * 700 - 50];
  const hit = lotAt(many, p);
  const inside = (i) => {
    const q = lotInfo(many, i).corners;
    // Convex: on the same side of every edge.
    const s = q.map((a, j) => {
      const b = q[(j + 1) % 4];
      return (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    });
    return s.every((v) => v >= -1e-3) || s.every((v) => v <= 1e-3);
  };
  const expect = Array.from({ length: 50 }, (_, i) => i).find(inside);
  assert.equal(hit?.index, expect, `point ${p}`);
}

// A station's ground: a point in its outline, whichever way round it runs.
const sq = [0, 0, 10, 0, 10, 5, 0, 5];
const back = [0, 5, 10, 5, 10, 0, 0, 0];
for (const q of [sq, back]) {
  assert.ok(inQuad(q, [5, 2]) && inQuad(q, [0, 0]) && !inQuad(q, [11, 2]) && !inQuad(q, [5, -0.1]));
}
assert.ok(!inQuad([], [0, 0]), "no outline holds nothing");
console.log("placement ok");
