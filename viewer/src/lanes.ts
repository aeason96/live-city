// Lane buildings: the small buildings packed along alleys, after Beijing's
// hutongs and Seoul's alley quarters. Courtyard houses behind a gate wall,
// narrow walk-ups with balconies and rooftop water tanks, shophouses with
// a shop open to the lane and homes above, and tiny eateries. Each comes
// plainer or smarter with how well off the neighbourhood is (`Lot.wealth`):
// patched render, tarps, crates and laundry in a poor quarter; fresh render,
// timber, glass and planters in a rich one. Anything hung over the paving
// stays within 0.8 m of the wall, so a 4 m alley stays open. Looks only:
// which style a building gets is picked in buildings.ts. No rules here.
import * as THREE from "three";
import { BAY, GLAZING, PAVING, STOREY_M, door, flatRoof, gable, hex, knob, prism, type Frame, type Lot, type Parts } from "./kit";
import { pick } from "./mesh";

/** Grey brick of courtyard walls and houses, weathered to fresh. */
const LANE_BRICK = hex([0x7d8085, 0x8a8c8e, 0x9a9a96, 0x6f7377]);
/** Dark grey roof tiles. */
const LANE_TILE = hex([0x45494f, 0x3d4147, 0x52565b]);
/** Gates: lacquer red, timber, dark green. */
const GATE = hex([0x9c2a22, 0x7a2420, 0x5b3b28, 0x2f4a3a]);
/** Walls of walk-ups in a poor quarter: faded render and red brick. */
const WORN_WALL = hex([0xc2b8a0, 0xb9b2a4, 0xa8a196, 0x8a4a3a, 0x9b5a44, 0xc9bfae]);
/** In a middling one. */
const PLAIN_WALL = hex([0xd8cdb8, 0xe0d6c2, 0x7b4434, 0xcfc8bc, 0xd9c7a8]);
/** In a rich one: fresh render, charcoal and warm timber. */
const SMART_WALL = hex([0xf0ece2, 0xe8e4da, 0x3a3c3f, 0xb07d52]);
const TIMBER = hex([0x9a6b45, 0xb07d52, 0x7a5236]);
/** Rooftop water tanks: Seoul green, blue, beige. */
const TANK = hex([0x3f7f5a, 0x3a6fa0, 0xd9cfae]);
/** Tarpaulins and plastic: blue, yellow, green, red. */
const TARP = hex([0x2f6fa8, 0xd9a72a, 0x3f8a5a, 0xb8382c]);
const CORRUGATED = hex([0x9aa0a3, 0x7f8a8f, 0xa8794f]);
const SHUTTER = new THREE.Color(0x9ea3a6);
const STEEL = new THREE.Color(0xc9ccd1);
const DARK = new THREE.Color(0x2b2b2d);
const LIT = new THREE.Color(0xf0cf8f);
const LEAF = hex([0x4f7a3c, 0x5c8a42, 0x466e36]);
const BARK = new THREE.Color(0x5a4636);
const LANTERN = new THREE.Color(0xd13b2a);
const SIGN = hex([0x1f4e79, 0x8b1e1e, 0x2f5d3e, 0xc9862a, 0xe8e2d4]);
const LAUNDRY = hex([0xf1f1ec, 0x2f5fa0, 0xc8372a, 0xe0b32a, 0x7a9a5a]);

/** Every colour list lane buildings pick from, by what it colours. */
export const LANE_PALETTES: Record<string, THREE.Color[]> = {
  "Lane brick, tiles and gates": [...LANE_BRICK, ...LANE_TILE, ...GATE],
  "Lane walls, poor to rich": [...WORN_WALL, ...PLAIN_WALL, ...SMART_WALL, ...TIMBER],
  "Lane tanks, tarps and laundry": [...TANK, ...TARP, ...LAUNDRY],
};

/** 0 in the poorest third of the town, 1 in the middle, 2 in the richest. */
const tier = (L: Lot) => (L.wealth < 1 / 3 ? 0 : L.wealth < 2 / 3 ? 1 : 2);
const wallFor = (L: Lot, k: number) => pick([WORN_WALL, PLAIN_WALL, SMART_WALL][tier(L)], k);

/** A small tree: a trunk and a boxy crown. */
function tree(parts: Parts, f: Frame, u: number, v: number, h: number, k: number) {
  f.box(parts.plain, u - 0.15, v - 0.15, u + 0.15, v + 0.15, 0, h * 0.55, BARK);
  const r = h * 0.28;
  prism(parts.plain, f, u, v, r, h * 0.5, h, pick(LEAF, k), 7, true);
}

/** Red stools and a low table on the paving in front of a shop. */
function stools(parts: Parts, f: Frame, u: number, k: number) {
  const c = pick(TARP, k);
  f.box(parts.plain, u - 0.3, -0.7, u + 0.3, -0.2, 0.55, 0.62, c);
  for (const du of [-0.55, 0.55]) f.box(parts.plain, u + du - 0.15, -0.6, u + du + 0.15, -0.3, 0, 0.4, c);
}

/** Planters either side of a door, for a smart street front. */
function planters(parts: Parts, f: Frame, us: number[], k: number) {
  for (const u of us) {
    f.box(parts.plain, u - 0.3, -0.55, u + 0.3, -0.05, 0, 0.45, DARK);
    f.box(parts.plain, u - 0.25, -0.5, u + 0.25, -0.1, 0.45, 0.95, pick(LEAF, k));
  }
}

/** Laundry on a line across a balcony or court. */
function laundry(parts: Parts, f: Frame, u0: number, u1: number, v: number, y: number, k: (n: number) => number) {
  f.box(parts.plain, u0, v - 0.01, u1, v + 0.01, y, y + 0.02, DARK);
  for (let u = u0 + 0.3, i = 0; u < u1 - 0.4; u += 0.55, i++) {
    f.box(parts.plain, u, v - 0.03, u + 0.4, v + 0.03, y - 0.6 - 0.2 * k(40 + i), y, pick(LAUNDRY, k(50 + i)));
  }
}

/**
 * The floors of a lane walk-up from `y0` up: balconies on the lane front,
 * and on the roof a water tank and a shed (poor) or a terrace (rich).
 */
function upperFloors(L: Lot, y0: number, floors: number, wall: THREE.Color) {
  const { parts, f, w, d, t } = L;
  const k = knob(t);
  const rich = tier(L) === 2;
  const poor = tier(L) === 0;
  const top = y0 + floors * STOREY_M;
  if (floors > 0) f.walls(rich ? parts.flat : parts.brick, 0, 0, w, d, y0, top, wall, rich ? BAY.flat : BAY.brick, STOREY_M);
  for (let i = 0; i < floors; i++) {
    const y = y0 + i * STOREY_M;
    // A shallow balcony on part of the front, a railing round it.
    const [bu0, bu1] = k(20 + i) < 0.5 ? [0.4, w * 0.55] : [w * 0.45, w - 0.4];
    if (i > 0 || y0 > 0) {
      f.slab(parts.plain, bu0, -0.7, bu1, 0, y, y + 0.15, rich ? DARK : STEEL);
      f.box(parts.plain, bu0, -0.72, bu1, -0.66, y + 0.15, y + 1.05, rich ? GLAZING : STEEL);
      if (poor || k(25 + i) < 0.3) laundry(parts, f, bu0 + 0.1, bu1 - 0.1, -0.45, y + 2.2, k);
    }
    // Air conditioners on the wall where nobody has tidied them away.
    if (!rich && k(30 + i) < 0.7) {
      const u = k(31 + i) < 0.5 ? w - 1.2 : bu1 + 0.2;
      if (u + 0.9 < w) f.box(parts.plain, u, -0.45, u + 0.85, 0, y + 0.4, y + 1.0, STEEL);
    }
    // Timber screens over the front of a smart house.
    if (rich && k(35) < 0.6) {
      for (let u = 0.3; u < w - 0.3; u += 0.35) f.box(parts.plain, u, -0.12, u + 0.08, -0.02, y + 0.3, y + STOREY_M - 0.2, pick(TIMBER, k(36)));
    }
  }
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  f.walls(parts.plain, 0, 0, w, d, top, top + (rich ? 1.0 : 0.5), rich ? GLAZING : wall);
  if (rich) {
    // A roof terrace: decking, planters and a parasol.
    f.top(parts.plain, 0.3, 0.3, w - 0.3, d * 0.6, top + 0.05, pick(TIMBER, k(37)));
    for (const u of [0.8, w - 0.8]) f.box(parts.plain, u - 0.4, d * 0.6 - 0.8, u + 0.4, d * 0.6, top, top + 0.8, pick(LEAF, k(38)));
    prism(parts.plain, f, w / 2, d * 0.3, 0.05, top, top + 2.2, DARK, 4);
    prism(parts.plain, f, w / 2, d * 0.3, 1.3, top + 2.1, top + 2.2, pick(SIGN, k(39)), 8);
  } else {
    // A water tank on stilts and, in a poor quarter, a shed built on top.
    const tu = k(41) < 0.5 ? 1.2 : w - 1.2;
    f.box(parts.plain, tu - 0.6, d - 2.0, tu + 0.6, d - 0.8, top, top + 0.6, STEEL);
    prism(parts.plain, f, tu, d - 1.4, 0.65, top + 0.6, top + 1.9, pick(TANK, k(42)), 10);
    if (poor && w > 4) {
      const su = tu < w / 2 ? w - 2.8 : 0.4;
      const [sv0, sv1] = [d - 3.4, d - 0.6];
      f.walls(parts.plain, su, sv0, su + 2.4, sv1, top, top + 2.1, pick(WORN_WALL, k(43)));
      f.face(parts.plain, [[su - 0.2, sv0 - 0.3, top + 2.35], [su + 2.6, sv0 - 0.3, top + 2.35], [su + 2.6, sv1 + 0.2, top + 2.05], [su - 0.2, sv1 + 0.2, top + 2.05]], pick(CORRUGATED, k(44)), [0, 0, 1]);
    }
  }
}

/**
 * Lane courtyard house, after a Beijing hutong house: a grey brick wall to
 * the lane with a small roofed gate, a paved court behind it and a single
 * or two-storey hall across the back under a dark tiled roof. A poor one
 * has filled its court with a lean-to, bicycles and laundry; a rich one
 * keeps a tree, red lanterns at the gate and glass across the hall.
 */
export function courtyardHouse(L: Lot): void {
  if (L.shopsBelow) return shophouse(L);
  const { parts, f, w, lotDepth, footprint, floors, t } = L;
  const k = knob(t);
  const level = tier(L);
  const brick = pick(level === 0 ? LANE_BRICK.slice(0, 2) : LANE_BRICK.slice(1), k(1));
  const tile = pick(LANE_TILE, k(2));
  const gate = pick(level === 2 ? GATE.slice(0, 2) : GATE, k(3));
  // The hall at the back; the court between it and the lane wall.
  const hd = Math.min(lotDepth - 4, 7, Math.max(5, footprint / w));
  const vc = Math.max(3, Math.min(lotDepth - hd - 0.5, 6));
  const [v0, v1] = [vc, vc + hd];
  const wallH = 2.6;
  // The wall to the lane, its coping tiled, with a gate in it.
  const gw = 1.4;
  const gu = k(4) < 0.5 ? 0.6 : w - 0.6 - gw;
  for (const [a, b] of [[0, gu], [gu + gw, w]]) {
    if (b - a > 0.05) f.walls(parts.plain, a, 0, b, 0.4, 0, wallH, brick);
  }
  f.face(parts.plain, [[0, -0.15, wallH], [w, -0.15, wallH], [w, 0.2, wallH + 0.35], [0, 0.2, wallH + 0.35]], tile, [0, -1, 1]);
  f.face(parts.plain, [[0, 0.55, wallH], [w, 0.55, wallH], [w, 0.2, wallH + 0.35], [0, 0.2, wallH + 0.35]], tile, [0, 1, 1]);
  // The gate: doors set back under a little roof of its own.
  f.face(parts.plain, [[gu, 0.3, 0.05], [gu + gw, 0.3, 0.05], [gu + gw, 0.3, 2.3], [gu, 0.3, 2.3]], gate, [0, -1, 0]);
  f.box(parts.plain, gu - 0.15, 0, gu, 0.4, 0, wallH + 0.3, brick);
  f.box(parts.plain, gu + gw, 0, gu + gw + 0.15, 0.4, 0, wallH + 0.3, brick);
  gable(parts, f, gu - 0.3, -0.5, gu + gw + 0.3, 0.9, wallH + 0.3, tile, brick, true, 0.45);
  // Side walls round the court.
  f.walls(parts.plain, 0, 0.4, 0.3, v0, 0, wallH, brick);
  f.walls(parts.plain, w - 0.3, 0.4, w, v0, 0, wallH, brick);
  f.top(parts.plain, 0.3, 0.4, w - 0.3, v0, 0.04, level === 2 ? PAVING : pick(LANE_BRICK, k(5)));
  // The hall.
  const top = Math.min(floors, 2) * STOREY_M;
  f.walls(parts.brick, 0, v0, w, v1, 0, top, brick, BAY.brick, STOREY_M);
  const ridge = gable(parts, f, 0, v0, w, v1, top, tile, brick, true, 0.3);
  f.box(parts.plain, -0.3, (v0 + v1) / 2 - 0.15, w + 0.3, (v0 + v1) / 2 + 0.15, ridge - 0.05, ridge + 0.25, tile);
  door(parts, f, w / 2, v0, 1, 2.2, gate);
  if (level === 2) {
    // Glass across the hall front, a tree and lanterns at the gate.
    f.face(parts.plain, [[0.6, v0 - 0.05, 0.3], [w / 2 - 0.7, v0 - 0.05, 0.3], [w / 2 - 0.7, v0 - 0.05, 2.4], [0.6, v0 - 0.05, 2.4]], LIT, [0, -1, 0]);
    f.face(parts.plain, [[w / 2 + 0.7, v0 - 0.05, 0.3], [w - 0.6, v0 - 0.05, 0.3], [w - 0.6, v0 - 0.05, 2.4], [w / 2 + 0.7, v0 - 0.05, 2.4]], LIT, [0, -1, 0]);
    if (vc >= 3) tree(parts, f, gu < w / 2 ? w - 1.5 : 1.5, vc / 2 + 0.4, 5.5, k(6));
    for (const u of [gu - 0.25, gu + gw + 0.25]) prism(parts.plain, f, u, -0.3, 0.2, 1.9, 2.4, LANTERN, 8);
  } else if (level === 0) {
    // A lean-to built into the court, a bicycle and laundry.
    const lu = gu < w / 2 ? w - 2.6 : 0.3;
    f.walls(parts.plain, lu, 0.6, lu + 2.3, Math.max(1.8, v0 - 0.8), 0, 2.2, pick(WORN_WALL, k(7)));
    f.face(parts.plain, [[lu - 0.1, 0.4, 2.4], [lu + 2.4, 0.4, 2.4], [lu + 2.4, Math.max(1.8, v0 - 0.8) + 0.1, 2.1], [lu - 0.1, Math.max(1.8, v0 - 0.8) + 0.1, 2.1]], pick(CORRUGATED, k(8)), [0, 0, 1]);
    const bu = gu < w / 2 ? gu + gw + 0.4 : gu - 1.9;
    if (bu > 0 && bu + 1.6 < w) {
      f.box(parts.plain, bu, -0.35, bu + 1.6, -0.3, 0.5, 0.55, DARK);
      prism(parts.plain, f, bu + 0.3, -0.33, 0.32, 0.2, 0.25, DARK, 8);
      prism(parts.plain, f, bu + 1.3, -0.33, 0.32, 0.2, 0.25, DARK, 8);
    }
    laundry(parts, f, 0.4, w - 0.4, v0 - 1, 2.3, k);
  } else if (vc >= 3 && k(9) < 0.6) {
    tree(parts, f, gu < w / 2 ? w - 1.4 : 1.4, vc / 2 + 0.4, 4.5, k(6));
  }
}

/**
 * Lane walk-up, after the small brick and render houses of flats that
 * line Seoul's alleys: two to five storeys on a narrow lot, balconies on
 * the lane front and a water tank on the roof. A poor one carries air
 * conditioners, laundry and a rooftop shed; a rich one timber screens and
 * a roof terrace.
 */
export function laneHouse(L: Lot): void {
  if (L.shopsBelow) return shophouse(L);
  const { parts, f, w, floors, t } = L;
  const k = knob(t);
  const wall = wallFor(L, k(1));
  upperFloors(L, 0, floors, wall);
  const du = k(2) < 0.5 ? 1.1 : w - 1.1;
  door(parts, f, du, 0, 1, 2.2, tier(L) === 2 ? pick(TIMBER, k(3)) : STEEL);
  if (tier(L) === 2) planters(parts, f, [du - 1, du + 1].filter((u) => u > 0.3 && u < w - 0.3), k(4));
}

/**
 * Lane shophouse: a shop open to the lane on the ground floor, its roller
 * shutter rolled up under a sign board, homes above. A poor one has a
 * tarpaulin awning, crates and stools out on the paving; a rich one a
 * timber-framed glass front, planters and a string of lights.
 */
export function shophouse(L: Lot): void {
  const { parts, f, w, d, floors, t } = L;
  if (!L.shopsBelow && L.homes > 0.5 && floors > 1 && L.homes * 75 > 0.6 * w * d * floors) return laneHouse(L);
  const k = knob(t);
  const level = tier(L);
  const wall = wallFor(L, k(1));
  const ground = 3.4;
  // The shop: side and back walls, the front open behind a recess.
  f.wall(parts.plain, w, 0, w, d, 0, ground, wall, [1, 0]);
  f.wall(parts.plain, w, d, 0, d, 0, ground, wall, [0, 1]);
  f.wall(parts.plain, 0, d, 0, 0, 0, ground, wall, [-1, 0]);
  f.face(parts.plain, [[0.3, 1.2, 0], [w - 0.3, 1.2, 0], [w - 0.3, 1.2, ground - 0.6], [0.3, 1.2, ground - 0.6]], level === 2 ? LIT : DARK, [0, -1, 0]);
  f.top(parts.plain, 0.3, 0, w - 0.3, 1.2, 0.03, PAVING);
  f.under(parts.plain, 0.3, 0, w - 0.3, 1.2, ground - 0.6, DARK);
  f.box(parts.plain, 0, 0, 0.3, 1.2, 0, ground, wall);
  f.box(parts.plain, w - 0.3, 0, w, 1.2, 0, ground, wall);
  // A counter inside the opening.
  f.box(parts.plain, 0.6, 1.3, w - 0.6, 1.9, 0, 1.0, level === 2 ? pick(TIMBER, k(2)) : STEEL);
  // The shutter box and the sign board over it.
  f.box(parts.plain, 0.3, -0.25, w - 0.3, 0.05, ground - 0.6, ground - 0.2, SHUTTER);
  f.box(parts.plain, 0, -0.3, w, 0, ground - 0.2, ground, pick(SIGN, k(3)));
  if (level === 2) {
    // Timber-framed glass across the front, planters and lights.
    f.face(parts.plain, [[0.3, 0.02, 0.1], [w - 0.3, 0.02, 0.1], [w - 0.3, 0.02, ground - 0.6], [0.3, 0.02, ground - 0.6]], GLAZING, [0, -1, 0]);
    for (let u = 0.3; u <= w - 0.3 + 1e-3; u += (w - 0.6) / Math.max(1, Math.round((w - 0.6) / 1.4))) {
      f.box(parts.plain, u - 0.05, -0.05, u + 0.05, 0.05, 0, ground - 0.6, pick(TIMBER, k(2)));
    }
    planters(parts, f, [0.5, w - 0.5], k(4));
    for (let u = 0.4; u < w - 0.2; u += 0.6) prism(parts.plain, f, u, -0.65, 0.06, ground - 0.5 - 0.15 * Math.sin(u), ground - 0.38 - 0.15 * Math.sin(u), LIT, 4);
  } else {
    // An awning; in a poor quarter a tarpaulin, crates and stools.
    const awning = level === 0 ? pick(TARP, k(5)) : pick(SIGN, k(6));
    f.face(parts.plain, [[0, 0, ground - 0.25], [w, 0, ground - 0.25], [w, -0.8, ground - 0.6], [0, -0.8, ground - 0.6]], awning, [0, -1, 1]);
    f.under(parts.plain, 0, -0.8, w, 0, ground - 0.61, awning);
    if (level === 0) {
      f.box(parts.plain, w - 1.0, -0.6, w - 0.4, -0.1, 0, 0.35, pick(TARP, k(7)));
      f.box(parts.plain, w - 0.95, -0.55, w - 0.45, -0.15, 0.35, 0.7, pick(TARP, k(8)));
    }
    if (w > 3.5) stools(parts, f, w < 6 ? w / 2 : 1.6, k(9));
  }
  upperFloors(L, ground, floors - 1, wall);
  if (floors === 1) {
    f.top(parts.plain, 0, 0, w, d, ground, flatRoof(t));
    f.walls(parts.plain, 0, 0, w, d, ground, ground + 0.4, wall);
  }
}

/**
 * Lane eatery: a one-room snack bar open to the lane over its counter. A
 * plain one steams dumplings in stacked baskets under a corrugated roof
 * with stools outside; a rich one is a café behind folding glass doors.
 */
export function laneStall(L: Lot) {
  const { parts, f, w, d, t } = L;
  const k = knob(t);
  const level = tier(L);
  const wall = wallFor(L, k(1));
  const h = 3;
  f.wall(parts.plain, w, 0, w, d, 0, h, wall, [1, 0]);
  f.wall(parts.plain, w, d, 0, d, 0, h, wall, [0, 1]);
  f.wall(parts.plain, 0, d, 0, 0, 0, h, wall, [-1, 0]);
  // The front: a counter, the opening over it, a lintel.
  f.wall(parts.plain, 0, 0, w, 0, 0, 1.05, level === 2 ? pick(TIMBER, k(2)) : wall, [0, -1]);
  f.top(parts.plain, 0, -0.25, w, 0.9, 1.05, level === 2 ? pick(TIMBER, k(2)) : STEEL);
  f.face(parts.plain, [[0, 0.9, 1.05], [w, 0.9, 1.05], [w, 0.9, 2.5], [0, 0.9, 2.5]], level === 2 ? LIT : DARK, [0, -1, 0]);
  f.wall(parts.plain, 0, 0, w, 0, 2.5, h, pick(SIGN, k(3)), [0, -1]);
  f.under(parts.plain, 0, 0, w, 0.9, 2.5, DARK);
  if (level === 2) {
    // Folding glass doors drawn back to one side, a bench and planters.
    f.face(parts.plain, [[0, -0.02, 1.05], [w * 0.3, -0.02, 1.05], [w * 0.3, -0.02, 2.5], [0, -0.02, 2.5]], GLAZING, [0, -1, 0]);
    f.box(parts.plain, w * 0.35, -0.6, w - 0.4, -0.2, 0.4, 0.48, pick(TIMBER, k(4)));
    planters(parts, f, [w - 0.3], k(5));
    f.top(parts.plain, 0, 0, w, d, h, flatRoof(t));
    f.walls(parts.plain, 0, 0, w, d, h, h + 0.6, wall);
  } else {
    // Steamer baskets on the counter, a lean corrugated roof, stools.
    for (let i = 0; i < Math.min(3, Math.floor(w / 1.4)); i++) {
      prism(parts.plain, f, 0.8 + i * 1.2, 0.1, 0.32, 1.05, 1.5 + 0.15 * Math.floor(k(10 + i) * 3), pick(TIMBER, k(11)), 10);
    }
    const roof = pick(CORRUGATED, k(6));
    f.face(parts.plain, [[-0.1, -0.7, h + 0.1], [w + 0.1, -0.7, h + 0.1], [w + 0.1, d + 0.1, h + 0.6], [-0.1, d + 0.1, h + 0.6]], roof, [0, -0.3, 1]);
    f.under(parts.plain, 0, -0.7, w, 0, h, roof);
    f.wall(parts.plain, 0, d, w, d, h, h + 0.6, wall, [0, 1]);
    if (w > 3) stools(parts, f, w / 2, k(7));
  }
}
