// The city's own buildings, each with a model of its own so a player can
// tell at a glance what stands on a lot: a brick school with a bell
// cupola and a playground, a stone library with a columned porch and a
// reading garden, a white clinic with a lit green cross over a canopied
// entrance and an ambulance bay. Each fills the front of its lot (the
// simulation gives it 60% of the lot) and uses the yard behind. Looks
// only; no rules here.
import * as THREE from "three";
import type { MeshBuilder } from "./mesh";
import { pick } from "./mesh";
import { BAY, DOOR, ENTRANCE, HEDGE, LAWN, PAVING, STOREY_M, door, flatRoof, hex, hipRoof, knob, patch, prism, type Lot } from "./kit";

/** Public kinds as `Sim.public_at` numbers them; 0 is not the city's. */
export const SCHOOL = 2;
export const LIBRARY = 3;
export const CLINIC = 4;
export const HIGH_SCHOOL = 5;
export const COLLEGE = 6;

const SCHOOL_BRICK = hex([0x9b4a36, 0xa8553c, 0x8c4632]);
const SLATE = hex([0x4f5358, 0x5a5f66]);
const WHITE_TRIM = new THREE.Color(0xf1ece0);
const CLOCK = new THREE.Color(0xf6f2e6);
const CLOCK_RIM = new THREE.Color(0x2a2b2d);
const BELL = new THREE.Color(0xb08d57);
const CUPOLA_CAP = new THREE.Color(0x5c9a85);
const ASPHALT = new THREE.Color(0x6e7072);
const COURT_LINE = new THREE.Color(0xf2efe6);
const PLAY = hex([0xd8482e, 0x2a6aa0, 0xe0b32a, 0x3f8a5a]);
const FENCE = new THREE.Color(0x3e5a46);
const FLAGPOLE = new THREE.Color(0xd9dcdf);
const FLAG = new THREE.Color(0x2f5fa0);
const LIBRARY_STONE = hex([0xe6dcc8, 0xeee8da, 0xdcd0b8]);
const LIBRARY_ROOF = new THREE.Color(0x7a8288);
const SKYLIGHT = new THREE.Color(0x8fb3c9);
const BENCH = new THREE.Color(0x7a5a3c);
const CLINIC_WALL = new THREE.Color(0xf4f4f0);
const CLINIC_BAND = hex([0x2b8a8a, 0x2f5fa0, 0x3f8a5a]);
const CROSS = new THREE.Color(0x2fae5a);
const BAY_LINE = new THREE.Color(0xe8c22a);

/** Draws what `draw` adds to `b` glowing in its own colour after dark. */
function lit(b: MeshBuilder, color: THREE.Color, strength: number, draw: () => void) {
  b.glow = [color.r * strength, color.g * strength, color.b * strength];
  draw();
  b.glow = null;
}

/** The yard behind the building, from v0 to the back of the lot. */
const yard = (L: Lot) => ({ v0: L.d + 0.5, v1: Math.max(L.d + 0.5, L.lotDepth - 0.5) });

/**
 * A school: two storeys of red brick under a low slate roof, a white
 * bell cupola with a clock over the entrance, a flagpole at the corner
 * and a fenced playground behind with a court marked out and a
 * climbing frame.
 */
export function school(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(SCHOOL_BRICK, k(1));
  const top = Math.max(2, floors) * STOREY_M;
  f.walls(parts.brick, 0, 0, w, d, 0, top, wall, BAY.brick * 1.2, STOREY_M);
  // A white band between the storeys and a cornice under the roof.
  f.walls(parts.plain, -0.08, -0.08, w + 0.08, d + 0.08, STOREY_M - 0.15, STOREY_M + 0.1, WHITE_TRIM);
  f.walls(parts.plain, -0.15, -0.15, w + 0.15, d + 0.15, top - 0.3, top, WHITE_TRIM);
  hipRoof(parts.plain, f, w, d, top, Math.min(w, d) * 0.22, pick(SLATE, k(2)));
  // The cupola: a white base with a clock to the street, an open belfry
  // with its bell, and a copper cap.
  const cu = w / 2;
  const s = Math.min(1.2, w * 0.09);
  const ridge = top + Math.min(w, d) * 0.22;
  const cv = Math.min(d / 2, s + 1.5);
  const base = ridge + 1.4;
  f.box(parts.plain, cu - s, cv - s, cu + s, cv + s, top, base, WHITE_TRIM);
  const c = s * 0.7;
  const cy = (ridge + base) / 2 + 0.2;
  f.face(parts.plain, [[cu - c, cv - s - 0.03, cy - c], [cu + c, cv - s - 0.03, cy - c], [cu + c, cv - s - 0.03, cy + c], [cu - c, cv - s - 0.03, cy + c]], CLOCK_RIM, [0, -1, 0]);
  lit(parts.plain, CLOCK, 0.6, () => {
    const r = c * 0.8;
    f.face(parts.plain, [[cu - r, cv - s - 0.06, cy - r], [cu + r, cv - s - 0.06, cy - r], [cu + r, cv - s - 0.06, cy + r], [cu - r, cv - s - 0.06, cy + r]], CLOCK, [0, -1, 0]);
  });
  f.box(parts.plain, cu - 0.04, cv - s - 0.12, cu + 0.04, cv - s - 0.06, cy, cy + c * 0.65, CLOCK_RIM);
  f.box(parts.plain, cu, cv - s - 0.12, cu + c * 0.5, cv - s - 0.06, cy - 0.04, cy + 0.04, CLOCK_RIM);
  const belfry = base + 1.5;
  for (const [pu, pv] of [[cu - s, cv - s], [cu + s, cv - s], [cu - s, cv + s], [cu + s, cv + s]]) {
    f.box(parts.plain, pu - 0.14 * Math.sign(pu - cu), pv - 0.14 * Math.sign(pv - cv), pu, pv, base, belfry, WHITE_TRIM);
  }
  prism(parts.plain, f, cu, cv, s * 0.35, base + 0.5, base + 1.2, BELL, 8);
  f.slab(parts.plain, cu - s - 0.15, cv - s - 0.15, cu + s + 0.15, cv + s + 0.15, belfry, belfry + 0.2, WHITE_TRIM);
  hipRoof(parts.plain, f.shifted(cu - s - 0.15, cv - s - 0.15), 2 * s + 0.3, 2 * s + 0.3, belfry + 0.2, 1.4, CUPOLA_CAP);
  // Double doors under a white pediment, and steps.
  door(parts, f, cu, 0, Math.min(3, w * 0.25), 2.6, pick(DOOR, k(3)));
  f.box(parts.plain, cu - 2, -0.5, cu + 2, 0, 2.8, 3.1, WHITE_TRIM);
  // Flagpole by the front corner.
  const fu = w > 10 ? 1.2 : w - 0.8;
  prism(parts.plain, f, fu, -1, 0.08, 0, top + 3, FLAGPOLE, 6);
  f.face(parts.plain, [[fu, -1, top + 3], [fu + 1.6, -1, top + 2.6], [fu + 1.6, -1, top + 1.8], [fu, -1, top + 2.2]], FLAG, [0, -1, 0]);
  f.face(parts.plain, [[fu + 1.6, -1, top + 2.6], [fu, -1, top + 3], [fu, -1, top + 2.2], [fu + 1.6, -1, top + 1.8]], FLAG, [0, 1, 0]);
  // The playground behind: asphalt, a court marked out, a climbing frame, a fence.
  const { v0, v1 } = yard(L);
  if (v1 - v0 < 3) return;
  patch(parts, f, 0.3, v0, w - 0.3, v1, 0.04, ASPHALT);
  const [m0, m1] = [Math.min(2, w * 0.15), Math.max(w * 0.6, w - 6)];
  const [n0, n1] = [v0 + 1, v1 - 1];
  if (m1 - m0 > 3 && n1 - n0 > 3) {
    for (const [a0, b0, a1, b1] of [
      [m0, n0, m1, n0 + 0.15],
      [m0, n1 - 0.15, m1, n1],
      [m0, n0, m0 + 0.15, n1],
      [m1 - 0.15, n0, m1, n1],
      [(m0 + m1) / 2 - 0.07, n0, (m0 + m1) / 2 + 0.07, n1],
    ]) {
      patch(parts, f, a0, b0, a1, b1, 0.06, COURT_LINE);
    }
  }
  // The climbing frame in the corner left over.
  const cf = w - 3.2;
  if (cf > m1 + 0.5 || w < 10) {
    const c = pick(PLAY, k(4));
    const [u0, u1, p0, p1] = [Math.max(0.6, cf), Math.min(w - 0.6, cf + 2.6), v0 + 1, Math.min(v1 - 0.6, v0 + 3.6)];
    for (const [pu, pv] of [[u0, p0], [u1, p0], [u0, p1], [u1, p1]]) f.box(parts.plain, pu - 0.07, pv - 0.07, pu + 0.07, pv + 0.07, 0, 2.2, c);
    f.box(parts.plain, u0, p0, u1, p1, 1.2, 1.32, pick(PLAY, k(5)));
    f.face(parts.plain, [[u0, p0 - 0.05, 2.2], [u1, p0 - 0.05, 2.2], [(u0 + u1) / 2, p0 - 0.05, 3]], pick(PLAY, k(6)), [0, -1, 0]);
    f.face(parts.plain, [[u1, p1 + 0.05, 2.2], [u0, p1 + 0.05, 2.2], [(u0 + u1) / 2, p1 + 0.05, 3]], pick(PLAY, k(6)), [0, 1, 0]);
  }
  for (const [a0, b0, a1, b1] of [
    [0, v1 - 0.06, w, v1 + 0.06],
    [-0.06, v0, 0.06, v1],
    [w - 0.06, v0, w + 0.06, v1],
  ]) {
    f.box(parts.plain, a0, b0, a1, b1, 0, 1.6, FENCE);
  }
}

/**
 * A library: one tall storey of pale stone with tall windows, a porch of
 * columns on steps across the front, a glazed skylight down the reading
 * room's roof and a hedged reading garden with benches behind.
 */
export function library(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const stone = pick(LIBRARY_STONE, k(1));
  const storey = STOREY_M * 1.5;
  const top = Math.max(2, floors) * storey * 0.75;
  const pv = Math.min(3.5, d * 0.2); // porch depth
  f.walls(parts.stone, 0, pv, w, d, 0, top, stone, BAY.stone * 1.4, top);
  // A plinth, a deep cornice and a parapet over a flat roof.
  f.walls(parts.plain, -0.15, pv - 0.15, w + 0.15, d + 0.15, 0, 0.6, stone.clone().multiplyScalar(0.9));
  f.walls(parts.plain, -0.3, pv - 0.3, w + 0.3, d + 0.3, top, top + 0.8, stone);
  f.top(parts.plain, -0.3, pv - 0.3, w + 0.3, d + 0.3, top + 0.8, LIBRARY_ROOF);
  // A glass skylight along the middle of the roof: a low glazed ridge.
  const [s0, s1] = [Math.min(w * 0.3, 3), Math.max(w * 0.7, w - 3)];
  const [r0, r1] = [pv + 1.5, d - 1.5];
  if (r1 > r0 && s1 > s0) {
    const mid = (s0 + s1) / 2;
    f.face(parts.plain, [[s0, r0, top + 0.85], [s0, r1, top + 0.85], [mid, r1, top + 2.2], [mid, r0, top + 2.2]], SKYLIGHT, [-1, 0, 1]);
    f.face(parts.plain, [[s1, r1, top + 0.85], [s1, r0, top + 0.85], [mid, r0, top + 2.2], [mid, r1, top + 2.2]], SKYLIGHT, [1, 0, 1]);
    f.face(parts.plain, [[s0, r0, top + 0.85], [mid, r0, top + 2.2], [s1, r0, top + 0.85]], SKYLIGHT, [0, -1, 0]);
    f.face(parts.plain, [[s1, r1, top + 0.85], [mid, r1, top + 2.2], [s0, r1, top + 0.85]], SKYLIGHT, [0, 1, 0]);
  }
  // The porch: steps, columns, and an entablature with a flat roof.
  const pw = Math.min(w - 1, Math.max(6, w * 0.6));
  const [a, b] = [(w - pw) / 2, (w + pw) / 2];
  for (let s = 0; s < 3; s++) f.box(parts.plain, a - 0.4 * (3 - s), -0.4 * (3 - s) + 0.4, b + 0.4 * (3 - s), pv, s * 0.2, (s + 1) * 0.2, stone);
  const cols = Math.max(2, Math.round(pw / 2.6));
  for (let i = 0; i < cols; i++) {
    const u = a + 0.5 + (i * (pw - 1)) / (cols - 1);
    prism(parts.plain, f, u, 0.9, 0.32, 0.6, top, stone, 10, false);
  }
  f.slab(parts.plain, a - 0.2, 0.3, b + 0.2, pv, top, top + 0.8, stone);
  door(parts, f, w / 2, pv, Math.min(2.4, pw * 0.3), 3.6, pick(DOOR, k(2)));
  // The reading garden: lawn, a paved path, benches, hedges round it.
  const { v0, v1 } = yard(L);
  if (v1 - v0 < 3) return;
  patch(parts, f, 0.3, v0, w - 0.3, v1, 0.04, pick(LAWN, k(3)));
  patch(parts, f, w / 2 - 0.7, v0, w / 2 + 0.7, v1 - 1, 0.06, PAVING);
  const vm = (v0 + v1) / 2;
  for (const side of [-1, 1]) {
    const u = w / 2 + side * 1.6;
    f.box(parts.plain, u - 0.25, vm - 0.9, u + 0.25, vm + 0.9, 0.4, 0.5, BENCH);
    f.box(parts.plain, u + side * 0.25 - 0.05, vm - 0.9, u + side * 0.25 + 0.05, vm + 0.9, 0.5, 0.95, BENCH);
  }
  f.box(parts.plain, 0, v1 - 0.8, w, v1, 0, 1.1, HEDGE);
  f.box(parts.plain, 0, v0, 0.8, v1 - 0.8, 0, 1.1, HEDGE);
  f.box(parts.plain, w - 0.8, v0, w, v1 - 0.8, 0, 1.1, HEDGE);
}

/**
 * A clinic: crisp white walls over a glazed ground floor, a coloured band
 * under the roof, a canopy on posts over a wide entrance, a lit green
 * cross on the front and an ambulance bay marked out behind.
 */
export function clinic(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const band = pick(CLINIC_BAND, k(1));
  const g = STOREY_M * 1.2;
  const top = g + Math.max(1, floors - 1) * STOREY_M;
  f.walls(parts.glass, 0.4, 0.4, w - 0.4, d - 0.4, 0, g, new THREE.Color(1, 1, 1), BAY.glass, g);
  f.walls(parts.office, 0, 0, w, d, g, top, CLINIC_WALL, BAY.office * 1.3, STOREY_M);
  f.under(parts.plain, 0, 0, w, d, g, CLINIC_WALL);
  f.walls(parts.plain, -0.05, -0.05, w + 0.05, d + 0.05, top - 0.7, top, band);
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  f.walls(parts.plain, 0, 0, w, d, top, top + 0.5, CLINIC_WALL);
  // The canopy over the entrance, on two posts.
  const cw = Math.min(w - 1, 7);
  const [c0, c1] = [(w - cw) / 2, (w + cw) / 2];
  f.slab(parts.plain, c0, -2.6, c1, 0.4, g - 0.4, g - 0.1, CLINIC_WALL);
  f.walls(parts.plain, c0, -2.6, c1, 0.4, g - 0.4, g - 0.1, band);
  for (const u of [c0 + 0.3, c1 - 0.3]) prism(parts.plain, f, u, -2.3, 0.1, 0, g - 0.4, CLINIC_WALL, 8, false);
  door(parts, f, w / 2, 0.4, Math.min(3, cw * 0.5), 2.6, ENTRANCE);
  // The green cross on a white panel, lit at night, above the canopy.
  const cu = w / 2;
  const s = Math.min(1.1, w * 0.08);
  const y = g + Math.min(2, (top - g) / 2);
  f.box(parts.plain, cu - s * 1.3, -0.2, cu + s * 1.3, 0, y - s * 1.3, y + s * 1.3, CLINIC_WALL);
  lit(parts.plain, CROSS, 1.2, () => {
    f.box(parts.plain, cu - s, -0.3, cu + s, -0.2, y - s * 0.33, y + s * 0.33, CROSS);
    f.box(parts.plain, cu - s * 0.33, -0.3, cu + s * 0.33, -0.2, y - s, y + s, CROSS);
  });
  // The ambulance bay behind: paving with a yellow box marked out.
  const { v0, v1 } = yard(L);
  if (v1 - v0 < 3) return;
  patch(parts, f, 0.3, v0, w - 0.3, v1, 0.04, PAVING.clone().multiplyScalar(0.85));
  const [b0, b1] = [Math.max(0.8, w / 2 - 2), Math.min(w - 0.8, w / 2 + 2)];
  const [p0, p1] = [v0 + 0.8, Math.min(v1 - 0.8, v0 + 8)];
  if (p1 - p0 > 2) {
    for (const [a0, q0, a1, q1] of [
      [b0, p0, b1, p0 + 0.15],
      [b0, p1 - 0.15, b1, p1],
      [b0, p0, b0 + 0.15, p1],
      [b1 - 0.15, p0, b1, p1],
    ]) {
      patch(parts, f, a0, q0, a1, q1, 0.06, BAY_LINE);
    }
  }
}
