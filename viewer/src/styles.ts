// Building styles after real architecture: each draws one kind of building
// (a house, a row, flats, a shop, an office, a workshop, a civic building)
// in the manner of a style people know, from Craftsman bungalows and
// Amsterdam canal houses to Haussmann blocks, Art Deco towers and
// Brutalist concrete. Which style a building gets is a matter of looks
// only, picked from its lot; buildings.ts lists them. No rules here.
import * as THREE from "three";
import {
  BAY,
  DOOR,
  DRIVE,
  ENTRANCE,
  GARAGE_DOOR,
  GLAZING,
  HOUSE_ROOF,
  LAWN,
  PAVING,
  SHOP_STOREY_M,
  STOREY_M,
  door,
  dome,
  flatRoof,
  gable,
  hex,
  hipRoof,
  knob,
  patch,
  prism,
  type Lot,
} from "./kit";
import { pick, type MeshBuilder } from "./mesh";

/**
 * Builds what `draw` adds to `b` so that it glows in its own `color` after
 * dark, `strength` times as bright: lit signs, paper lanterns, doors.
 */
export function lit(b: MeshBuilder, color: THREE.Color, strength: number, draw: () => void) {
  b.glow = [color.r * strength, color.g * strength, color.b * strength];
  draw();
  b.glow = null;
}

const CRAFTSMAN_WALL = hex([0x7d8b6a, 0x6b5848, 0xc49a4a, 0x5f7286, 0x9a6b4f, 0x8a8f78]);
const TRIM = new THREE.Color(0xf1ece0);
const STONE_PIER = new THREE.Color(0x9a8f80);
const MODERN_WALL = hex([0xf2f0ea, 0x3b3e42, 0xa8774f, 0xbdbab3, 0xe9e6df]);
const BROWNSTONE = hex([0x7a5340, 0x8a5c45, 0x6e4a3a, 0x9b4a36, 0x844f3c]);
const CANAL_BRICK = hex([0x5e3127, 0x7b3b2a, 0x3d3a3a, 0x8c6a4f, 0xe9e4da, 0x6a2f2a]);
const PARIS_STONE = hex([0xe8dcc4, 0xddd0b5, 0xefe6d3, 0xe2d5bc]);
const ZINC = new THREE.Color(0x6d7680);
const IRON = new THREE.Color(0x2a2b2d);
const TERRACOTTA = new THREE.Color(0xb5653f);
const MODERNIST = hex([0xf1f0ec, 0xe4e1d8, 0xeae4d6]);
const ACCENTS = hex([0xc8372a, 0xe0b32a, 0x2f5fa0, 0x3f8a5a]);
const TOWER_WALL = hex([0xdedad2, 0xc9ccd0, 0xb9c4c9, 0xe7e2d8]);
const DECO_STONE = hex([0xe3d6bd, 0xd9c7a3, 0xc9a87c, 0xcfc3ad]);
const STEEL = new THREE.Color(0xc9ccd1);
const CONCRETE = hex([0xa9a59d, 0xb7b2a8, 0x9c988f]);
const TOWER_GLASS = hex([0x8fb3c9, 0x7e9aa8, 0x7fa89a, 0x9aa7b8]);
const CROWN = hex([0x9aa3a8, 0x5c9a85, 0xb08d57]);
const FALSE_FRONT = hex([0x9b4a36, 0xd9c9a8, 0x6f8a8a, 0xb88a5a, 0x7d2f2f, 0xe8e0cc]);
const SIGN = hex([0x1f4e79, 0x8b1e1e, 0x2f5d3e, 0x1d1f22, 0xc9862a]);
const IZAKAYA_TIMBER = hex([0x4a3426, 0x5b3b28, 0x3a2c24, 0x6b4a32]);
const IZAKAYA_UPPER = hex([0xd9d0bf, 0xc8bfae, 0xb8afa2, 0xe3ddd0, 0x9a948a]);
const NOREN = hex([0x23395b, 0x8e2a22, 0x2b2b2b, 0xe8e2d4, 0x7a5a2b]);
const LANTERN = hex([0xd13b2a, 0xe0552f, 0xf2e6c8]);
const SHOJI = new THREE.Color(0xf0cf8f);
const EAVE = new THREE.Color(0x3d3f42);
const HANGAR = hex([0xa9adab, 0x8a9a86, 0x9b6b4f, 0xb9b39f]);
const MILL_BRICK = hex([0x8a3f2c, 0x9b5136, 0x7a4a3a]);
const LIMESTONE = hex([0xeee8da, 0xe6dcc8, 0xf2efe7]);
const LEAD = hex([0x8d969c, 0x5c9a85, 0x7a8288]);
const CORTEN = hex([0x8c4a2f, 0xf1f0ec, 0x2f3236, 0xa8774f]);

/** Every colour list the styles pick from, by what it colours. */
export const STYLE_PALETTES: Record<string, THREE.Color[]> = {
  "Craftsman walls": CRAFTSMAN_WALL,
  "Modern house walls": MODERN_WALL,
  Brownstones: BROWNSTONE,
  "Canal house brick": CANAL_BRICK,
  "Paris stone": PARIS_STONE,
  "Modernist render and accents": [...MODERNIST, ...ACCENTS],
  "Art Deco stone": DECO_STONE,
  Concrete: CONCRETE,
  "Tower glass": TOWER_GLASS,
  "False fronts and signs": [...FALSE_FRONT, ...SIGN],
  "Izakaya timber, noren and lanterns": [...IZAKAYA_TIMBER, ...NOREN, ...LANTERN],
  "Hangars and mills": [...HANGAR, ...MILL_BRICK],
  "Civic stone, domes and cladding": [...LIMESTONE, ...LEAD, ...CORTEN],
};

/**
 * The yard of a house set back `v0` from the street: lawn, a drive down
 * the left side and a path to the door at `du`.
 */
function yard(L: Lot, v0: number, v1: number, du: number, driveTo: number) {
  const { parts, f, w, t } = L;
  const k = knob(t);
  patch(parts, f, 0, 0, w, v1 + 2, 0.03, pick(LAWN, k(4)));
  patch(parts, f, 0.8, 0, 3.8, driveTo, 0.06, DRIVE);
  patch(parts, f, du - 0.6, 0, du + 0.6, v0 - 0.6, 0.06, PAVING);
}

/** Size of a detached house's main block on its lot. */
function houseSize(L: Lot) {
  const hu0 = 4.2;
  const hw = Math.min(L.w - 0.8 - hu0, Math.max(6, Math.sqrt(L.footprint * 1.4)));
  const hd = Math.min(Math.max(6, L.footprint / hw), L.lotDepth * 0.5);
  const v0 = Math.min(7, Math.max(3, L.lotDepth - hd - 8));
  return { hu0, hu1: hu0 + hw, hw, hd, v0, v1: v0 + hd };
}

/**
 * Craftsman bungalow: a low, wide gable to the street with deep eaves, a
 * porch across the front on tapered posts over stone piers.
 */
export function craftsman(L: Lot) {
  const { parts, w, t } = L;
  const k = knob(t);
  const f = k(1) < 0.5 ? L.f : L.f.mirrored(w);
  const { hu0, hu1, hw, v0, v1 } = houseSize(L);
  const top = Math.min(L.floors, 2) * STOREY_M - (L.floors > 1 ? 1 : 0);
  const wall = pick(CRAFTSMAN_WALL, k(2));
  const roof = pick(HOUSE_ROOF, k(3));
  f.walls(parts.house, hu0, v0, hu1, v1, 0, top, wall, BAY.house, STOREY_M);
  gable(parts, f, hu0, v0, hu1, v1, top, roof, wall, false, 0.28);
  // Porch: a roof across the front on posts.
  const pv = v0 - 2.6;
  f.face(parts.plain, [[hu0 - 0.4, v0, 3.1], [hu1 + 0.4, v0, 3.1], [hu1 + 0.4, pv - 0.4, 2.7], [hu0 - 0.4, pv - 0.4, 2.7]], roof, [0, -1, 1]);
  f.under(parts.plain, hu0 - 0.4, pv - 0.4, hu1 + 0.4, v0, 2.7, TRIM);
  f.box(parts.plain, hu0, pv, hu1, v0, 0, 0.5, STONE_PIER); // porch deck
  const posts = hw > 9 ? 3 : 2;
  for (let i = 0; i < posts; i++) {
    const u = hu0 + 0.4 + (i * (hw - 0.8)) / (posts - 1);
    f.box(parts.plain, u - 0.4, pv, u + 0.4, pv + 0.8, 0.5, 1.4, STONE_PIER);
    f.box(parts.plain, u - 0.2, pv + 0.2, u + 0.2, pv + 0.6, 1.4, 2.7, TRIM);
  }
  const du = hu0 + hw * (0.35 + 0.3 * k(10));
  door(parts, f, du, v0, 1, 2.3, pick(DOOR, k(11)));
  yard(L, pv, v1, du, v0 + 5);
  // A shed dormer on the roof of a storey-and-a-half.
  if (L.floors > 1) f.box(parts.house, hu0 + hw * 0.3, v0 + 2, hu0 + hw * 0.7, v0 + 4, top, top + 2, wall);
}

/**
 * Modern house: flat-roofed boxes, the upper one cantilevered over the
 * lower, a wall of glass and a carport.
 */
export function modernHouse(L: Lot) {
  const { parts, w, t } = L;
  const k = knob(t);
  const f = k(1) < 0.5 ? L.f : L.f.mirrored(w);
  const { hu0, hu1, hw, hd, v0, v1 } = houseSize(L);
  const lower = pick(MODERN_WALL, k(2));
  const upper = pick(MODERN_WALL, (k(3) + 0.4) % 1);
  const roof = flatRoof(t);
  // Ground floor: solid on the drive side, glass to the garden.
  const split = hu0 + hw * 0.4;
  f.walls(parts.house, hu0, v0, split, v1, 0, STOREY_M, lower, BAY.house, STOREY_M);
  f.walls(parts.glass, split, v0 + 0.6, hu1, v1, 0, STOREY_M, new THREE.Color(1, 1, 1), BAY.glass, STOREY_M);
  f.top(parts.plain, hu0, v0, hu1, v1, STOREY_M, roof);
  if (L.floors >= 2) {
    // Upper box slid forward and sideways, hanging over the yard.
    const [a, b] = [hu0 + hw * 0.15, Math.min(w - 0.6, hu1 + 1.2)];
    const [c, e] = [v0 - 2.2, v0 + hd * 0.8];
    f.walls(parts.house, a, c, b, e, STOREY_M, 2 * STOREY_M, upper, BAY.house, STOREY_M);
    f.under(parts.plain, a, c, b, v0, STOREY_M, upper);
    f.slab(parts.plain, a - 0.3, c - 0.3, b + 0.3, e + 0.3, 2 * STOREY_M, 2 * STOREY_M + 0.3, roof);
  } else {
    f.slab(parts.plain, hu0 - 0.6, v0 - 1.2, hu1 + 0.6, v1 + 0.3, STOREY_M, STOREY_M + 0.3, roof);
  }
  // Carport over the drive.
  f.slab(parts.plain, 0.6, v0 - 0.5, 4.0, v0 + 5.5, 2.6, 2.8, roof);
  for (const v of [v0 - 0.3, v0 + 5.3]) f.box(parts.plain, 3.7, v, 3.9, v + 0.2, 0, 2.6, PAVING);
  const du = split - 1.2;
  door(parts, f, du, v0, 1.1, 2.4, pick([ENTRANCE, ...DOOR.slice(0, 3)], k(11)));
  yard(L, v0, v1, du, v0 + 5.5);
}

/**
 * Brownstones: flat-roofed houses of brown stone with a heavy cornice and
 * a stoop of steps up to a raised front door; some with a bay window.
 */
export function brownstone(L: Lot) {
  const { parts, f, w, d, floors, row: n } = L;
  const hw = w / n;
  const hd = Math.min(d, 14);
  for (let i = 0; i < n; i++) {
    const k = knob(L.t + i * 0.137);
    const [u0, u1] = [i * hw, (i + 1) * hw];
    const wall = pick(BROWNSTONE, k(1));
    const top = (floors + 0.4) * STOREY_M;
    f.walls(parts.brick, u0, 0, u1, hd, 0, top, wall, BAY.brick, STOREY_M);
    f.top(parts.plain, u0, 0, u1, hd, top, flatRoof(k(2)));
    // Cornice.
    const trim = k(3) < 0.5 ? TRIM : wall.clone().multiplyScalar(0.7);
    f.slab(parts.plain, u0, -0.7, u1, 0.2, top - 0.2, top + 0.6, trim);
    // A bay window on some.
    if (k(4) < 0.45 && hw >= 5) {
      const bu = k(5) < 0.5 ? u0 + 0.6 : u1 - 3.2;
      f.walls(parts.brick, bu, -0.9, bu + 2.6, 0, 1.4, top - 0.8, wall, BAY.brick, STOREY_M);
      f.top(parts.plain, bu, -0.9, bu + 2.6, 0, top - 0.8, trim);
    }
    // The stoop: steps up to a door a half storey above the pavement.
    const du = (i + Math.floor(k(6) * 2)) % 2 ? u1 - 1.2 : u0 + 1.2;
    for (let s = 0; s < 5; s++) f.box(parts.plain, du - 0.9, -2.5 + s * 0.48, du + 0.9, 0, 0, 0.28 * (s + 1), STONE_PIER);
    f.face(parts.plain, [[du - 0.55, -0.06, 1.4], [du + 0.55, -0.06, 1.4], [du + 0.55, -0.06, 3.7], [du - 0.55, -0.06, 3.7]], pick(DOOR, k(7)), [0, -1, 0]);
  }
}

/**
 * Amsterdam canal houses: tall, narrow brick houses with a stepped or neck
 * gable to the street and a hoist beam at the top.
 */
export function canalHouse(L: Lot) {
  const { parts, f, w, d, floors, row: n } = L;
  const hw = w / n;
  const hd = Math.min(d, 13);
  for (let i = 0; i < n; i++) {
    const k = knob(L.t + i * 0.173);
    const [u0, u1] = [i * hw, (i + 1) * hw];
    const wall = pick(CANAL_BRICK, k(1));
    const top = (floors + (k(2) < 0.5 ? 1 : 0)) * STOREY_M;
    f.walls(parts.brick, u0, 0, u1, hd, 0, top, wall, BAY.brick, STOREY_M);
    const rise = Math.min(hw * 0.9, 6);
    gable(parts, f, u0 + 0.2, 0.4, u1 - 0.2, hd, top, pick(HOUSE_ROOF, k(3)), wall, false, rise / (hw - 0.4));
    // The street gable, built up in front of the roof.
    const trim = k(4) < 0.6 ? TRIM : wall;
    if (k(5) < 0.6) {
      const steps = 4;
      for (let s = 0; s < steps; s++) {
        const inset = ((hw - 1.4) / 2) * (s / steps);
        f.box(parts.brick, u0 + inset, 0, u1 - inset, 0.4, top + (s * rise) / steps, top + ((s + 1) * rise) / steps, wall);
        f.box(parts.plain, u0 + inset - 0.1, -0.1, u0 + inset + 0.5, 0.5, top + ((s + 1) * rise) / steps, top + ((s + 1) * rise) / steps + 0.25, trim);
        f.box(parts.plain, u1 - inset - 0.5, -0.1, u1 - inset + 0.1, 0.5, top + ((s + 1) * rise) / steps, top + ((s + 1) * rise) / steps + 0.25, trim);
      }
    } else {
      // Neck gable: a tall middle panel with curved shoulders (as steps).
      const um = (u0 + u1) / 2;
      f.box(parts.brick, um - hw * 0.25, 0, um + hw * 0.25, 0.4, top, top + rise, wall);
      f.box(parts.brick, u0 + 0.3, 0, u1 - 0.3, 0.4, top, top + rise * 0.3, wall);
      f.slab(parts.plain, um - hw * 0.3, -0.15, um + hw * 0.3, 0.5, top + rise, top + rise + 0.35, trim);
    }
    // Hoist beam under the top of the gable.
    const um = (u0 + u1) / 2;
    f.slab(parts.plain, um - 0.12, -1.2, um + 0.12, 0, top + rise - 1.2, top + rise - 0.9, IRON);
    door(parts, f, k(6) < 0.5 ? u0 + 1 : u1 - 1, 0, 1, 2.3, pick(DOOR, k(7)));
  }
}

/**
 * Haussmann block: cream stone, continuous iron balconies on the second
 * and top floors, a zinc mansard roof with dormers and chimney stacks.
 */
export function haussmann(L: Lot) {
  const { parts, f, w, d, floors, t, shopsBelow } = L;
  const k = knob(t);
  const wall = pick(PARIS_STONE, k(1));
  const base = shopsBelow ? SHOP_STOREY_M : STOREY_M + 0.6;
  // Ground floor: shops, or a heavier base with a carriage door.
  if (shopsBelow) f.walls(parts.flat, 0, 0, w, d, 0, base, wall, BAY.flat, SHOP_STOREY_M, parts.shop, wall);
  else {
    f.walls(parts.stone, 0, 0, w, d, 0, base, wall.clone().multiplyScalar(0.92), BAY.stone, base);
    door(parts, f, w / 2, 0, 2.6, 3.4, pick(DOOR, k(2)));
  }
  const top = base + (floors - 2) * STOREY_M;
  f.walls(parts.stone, 0, 0, w, d, base, top, wall, BAY.stone, STOREY_M);
  // Balconies: the second floor and the last below the roof.
  for (const y of [base + STOREY_M, top - STOREY_M]) {
    if (y <= base) continue;
    f.slab(parts.plain, 0, -0.8, w, 0, y - 0.2, y, wall);
    f.box(parts.plain, 0, -0.8, w, -0.72, y + 0.9, y + 1, IRON);
    for (let u = 0.3; u < w; u += 1.2) f.box(parts.plain, u, -0.8, u + 0.06, -0.74, y, y + 0.9, IRON);
  }
  f.slab(parts.plain, -0.2, -0.5, w + 0.2, d, top, top + 0.4, wall); // cornice
  // Mansard: steep zinc slopes, a flat top, dormers on the street side.
  const m = 1.4;
  const mt = top + 0.4 + STOREY_M;
  f.face(parts.plain, [[0, 0, top + 0.4], [w, 0, top + 0.4], [w - m, m, mt], [m, m, mt]], ZINC, [0, -1, 0.4]);
  f.face(parts.plain, [[0, d, top + 0.4], [w, d, top + 0.4], [w - m, d - m, mt], [m, d - m, mt]], ZINC, [0, 1, 0.4]);
  f.face(parts.plain, [[0, 0, top + 0.4], [0, d, top + 0.4], [m, d - m, mt], [m, m, mt]], ZINC, [-1, 0, 0.4]);
  f.face(parts.plain, [[w, 0, top + 0.4], [w, d, top + 0.4], [w - m, d - m, mt], [w - m, m, mt]], ZINC, [1, 0, 0.4]);
  f.top(parts.plain, m, m, w - m, d - m, mt, ZINC);
  for (let u = 1.6; u + 1.6 < w; u += BAY.stone) {
    f.walls(parts.stone, u, 0.5, u + 1.3, 1.6, top + 0.4, top + 0.4 + 2.2, wall, BAY.stone, 2.2);
    gable(parts, f, u, 0.5, u + 1.3, 1.6, top + 2.6, ZINC, wall, false, 0.6);
  }
  for (let u = 2; u < w - 2; u += Math.max(4, w / 4)) f.box(parts.plain, u, d / 2 - 0.5, u + 1.8, d / 2 + 0.5, mt, mt + 1.6, TERRACOTTA);
}

/**
 * Modernist slab after Le Corbusier: raised on pilotis, ribbon windows,
 * a roof terrace and a few bays in primary colours.
 */
export function modernist(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(MODERNIST, k(1));
  const lift = STOREY_M + 0.6;
  // Pilotis: columns around the edge, a glass lobby set back between them.
  const cols = Math.max(2, Math.round(w / 6));
  for (let i = 0; i <= cols; i++) {
    const u = 0.4 + (i * (w - 0.8)) / cols;
    for (const v of [0.4, d - 0.4]) f.box(parts.plain, u - 0.35, v - 0.35, u + 0.35, v + 0.35, 0, lift, wall);
  }
  f.walls(parts.glass, 3, 3, w - 3, d - 3, 0, lift, new THREE.Color(1, 1, 1), BAY.glass, lift);
  door(parts, f, w / 2, 3, 2, 2.6, ENTRANCE);
  const top = lift + (floors - 1) * STOREY_M;
  f.walls(parts.ribbon, 0, 0, w, d, lift, top, wall, BAY.ribbon, STOREY_M);
  f.under(parts.plain, 0, 0, w, d, lift, wall);
  // Colour in a few balcony bays.
  for (let i = 0; i < Math.min(8, floors); i++) {
    const bay = Math.floor(hash01x(t, i, 1) * Math.max(1, Math.floor(w / 3)));
    const fl = 1 + Math.floor(hash01x(t, i, 2) * (floors - 1));
    f.box(parts.plain, bay * 3 + 0.3, -0.12, bay * 3 + 2.7, 0, lift + (fl - 1) * STOREY_M + 0.3, lift + fl * STOREY_M - 0.3, pick(ACCENTS, hash01x(t, i, 3)));
  }
  // Roof terrace: parapet and a curved-looking stair tower.
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  f.walls(parts.plain, 0, 0, w, d, top, top + 1.1, wall);
  prism(parts.plain, f, w * 0.7, d * 0.5, Math.min(3, d / 4), top, top + 3, wall, 10);
}

/** A small extra hash so the modernist accents differ by floor and bay. */
function hash01x(t: number, a: number, b: number) {
  return knob(t + a * 0.0731)(b + 40);
}

/**
 * Residential tower: a two-storey podium and a slimmer tower on it, with
 * balconies wrapping its corners and a frame crowning the top.
 */
export function residentialTower(L: Lot) {
  const { parts, f, w, d, floors, t, shopsBelow } = L;
  const k = knob(t);
  const wall = pick(TOWER_WALL, k(1));
  const pod = 2 * STOREY_M + (shopsBelow ? 1 : 0);
  if (shopsBelow) f.walls(parts.flat, 0, 0, w, d, 0, pod, wall, BAY.flat, SHOP_STOREY_M, parts.shop, wall);
  else f.walls(parts.glass, 0, 0, w, d, 0, pod, wall, BAY.glass, STOREY_M);
  f.top(parts.plain, 0, 0, w, d, pod, flatRoof(t));
  if (!shopsBelow) door(parts, f, w / 2, 0, 2.4, 2.8, ENTRANCE);
  const [a, b] = [w * 0.18, w * 0.82];
  const [c, e] = [d * 0.15, d * 0.85];
  const top = pod + (floors - 2) * STOREY_M;
  f.walls(parts.flat, a, c, b, e, pod, top, wall, BAY.flat, STOREY_M);
  // Corner balconies, floor by floor, alternating corners.
  for (let i = 0; i < floors - 2; i++) {
    const y = pod + i * STOREY_M + 0.1;
    const left = i % 2 === 0;
    const u = left ? a - 1.2 : b - 4;
    f.slab(parts.plain, u, c - 1.2, u + 5.2, c + 3, y, y + 0.2, wall);
    f.box(parts.glass, u, c - 1.2, u + 5.2, c - 1.1, y + 0.2, y + 1.1, new THREE.Color(0.8, 0.85, 0.9));
  }
  f.top(parts.plain, a, c, b, e, top, flatRoof(t));
  // Crown: an open frame above the roof.
  for (const [p, q, r, s] of [[a, c, b, c + 0.4], [a, e - 0.4, b, e], [a, c, a + 0.4, e], [b - 0.4, c, b, e]] as const) {
    f.box(parts.plain, p, q, r, s, top + 3, top + 3.6, wall);
  }
  for (const [u, v] of [[a, c], [b - 0.4, c], [a, e - 0.4], [b - 0.4, e - 0.4]] as const) f.box(parts.plain, u, v, u + 0.4, v + 0.4, top, top + 3, wall);
}

/**
 * Art Deco tower: limestone set back in tiers like a wedding cake, strong
 * vertical piers and, on the tallest, a stepped crown and steel spire.
 */
export function artDeco(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(DECO_STONE, k(1));
  const tiers = floors >= 15 ? 3 : 2;
  const splits = tiers === 3 ? [0.55, 0.8, 1] : [0.7, 1];
  let y = 0;
  let prev = 0;
  for (let i = 0; i < tiers; i++) {
    const fl = Math.max(1, Math.round(splits[i] * floors) - prev);
    prev += fl;
    const ins = i * Math.min(w, d) * 0.13;
    const y1 = y + fl * STOREY_M;
    f.walls(parts.deco, ins, ins, w - ins, d - ins, y, y1, wall, BAY.deco, STOREY_M);
    f.top(parts.plain, ins, ins, w - ins, d - ins, y1, wall.clone().multiplyScalar(0.85));
    // A band at each setback.
    f.walls(parts.plain, ins - 0.2, ins - 0.2, w - ins + 0.2, d - ins + 0.2, y1 - 0.5, y1 + 0.3, wall.clone().multiplyScalar(0.9));
    y = y1;
  }
  const ins = (tiers - 1) * Math.min(w, d) * 0.13;
  // Grand entrance.
  door(parts, f, w / 2, 0, 3.2, 4.5, ENTRANCE);
  f.box(parts.plain, w / 2 - 2.4, -0.3, w / 2 + 2.4, 0.2, 4.5, 5.6, STEEL);
  if (floors >= 12) {
    // Stepped crown and spire.
    let [a, b, c, e] = [ins + 1, w - ins - 1, ins + 1, d - ins - 1];
    for (let s = 0; s < 3; s++) {
      f.walls(parts.deco, a, c, b, e, y, y + 3, wall, BAY.deco, 3);
      f.top(parts.plain, a, c, b, e, y + 3, wall);
      y += 3;
      const shrink = Math.min(b - a, e - c) * 0.18;
      [a, b, c, e] = [a + shrink, b - shrink, c + shrink, e - shrink];
    }
    prism(parts.plain, f, w / 2, d / 2, 0.6, y, y + floors * 0.9, STEEL, 6);
  }
}

/**
 * Brutalist block: board-marked concrete with deep-set windows, the upper
 * floors cantilevered out over a recessed ground floor, vertical fins.
 */
export function brutalist(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(CONCRETE, k(1));
  const base = 2 * STOREY_M;
  f.walls(parts.glass, 2, 2, w - 2, d - 2, 0, base, wall, BAY.glass, STOREY_M);
  door(parts, f, w / 2, 2, 2.4, 2.8, ENTRANCE);
  // Massive piers carrying the upper floors.
  for (const u of [2, w / 2, w - 2]) for (const v of [2, d - 2]) f.box(parts.plain, u - 0.6, v - 0.6, u + 0.6, v + 0.6, 0, base, wall);
  const o = 1.2;
  const top = base + (Math.max(1, floors - 2)) * STOREY_M;
  f.walls(parts.brut, -o, -o, w + o, d + o, base, top, wall, BAY.brut, STOREY_M);
  f.under(parts.plain, -o, -o, w + o, d + o, base, wall.clone().multiplyScalar(0.8));
  for (let u = -o; u <= w + o + 0.01; u += BAY.brut * 2) f.box(parts.plain, u - 0.2, -o - 0.8, u + 0.2, -o, base, top + 0.8, wall);
  f.top(parts.plain, -o, -o, w + o, d + o, top, wall.clone().multiplyScalar(0.9));
  f.walls(parts.plain, -o, -o, w + o, d + o, top, top + 0.8, wall);
}

/**
 * Glass tower on a podium with a pyramid crown and a mast, after the
 * postmodern towers of the 1980s.
 */
export function crownTower(L: Lot) {
  const { parts, f, w, d, floors, t, shopsBelow } = L;
  const k = knob(t);
  const glass = pick(TOWER_GLASS, k(1));
  const pod = 3 * STOREY_M;
  f.walls(shopsBelow ? parts.shop : parts.office, 0, 0, w, d, 0, pod, glass, shopsBelow ? BAY.shop : BAY.office, shopsBelow ? SHOP_STOREY_M : STOREY_M);
  f.top(parts.plain, 0, 0, w, d, pod, flatRoof(t));
  door(parts, f, w / 2, 0, 3, 3.2, ENTRANCE);
  const s = Math.min(w, d) * 0.6;
  const [a, c] = [(w - s) / 2, (d - s) / 2];
  const top = pod + (floors - 3) * STOREY_M;
  f.walls(parts.glass, a, c, a + s, c + s, pod, top, glass, BAY.glass, STOREY_M);
  // Pyramid crown over the tower.
  hipRoof(parts.plain, f.shifted(a, c), s, s, top, s * 0.55, pick(CROWN, k(2)));
  prism(parts.plain, f, w / 2, d / 2, 0.25, top + s * 0.5, top + s * 0.55 + 8, STEEL, 6);
}

/**
 * Main-street false front: a tall square parapet in front of a lower roof,
 * a cornice, a painted sign band and a shop window below.
 */
export function falseFront(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(FALSE_FRONT, k(1));
  const top = SHOP_STOREY_M + (floors - 1) * STOREY_M;
  f.walls(parts.flat, 0, 0, w, d, 0, SHOP_STOREY_M, wall, BAY.flat, SHOP_STOREY_M, parts.shop, wall);
  if (floors > 1) f.walls(parts.brick, 0, 0, w, d, SHOP_STOREY_M, top, wall, BAY.brick, STOREY_M);
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  // The false front rises above the roof, stepped or square.
  const rise = 3;
  const um = w / 2;
  f.box(parts.brick, 0, 0, w, 0.4, top, top + rise, wall);
  f.slab(parts.plain, -0.2, -0.5, w + 0.2, 0.5, top + rise - 0.1, top + rise + 0.3, TRIM);
  // A raised centre panel with the building's name, on most.
  if (k(2) < 0.7) {
    f.box(parts.brick, um - w * 0.22, 0, um + w * 0.22, 0.4, top + rise + 0.3, top + rise + 1.8, wall);
    f.slab(parts.plain, um - w * 0.24, -0.3, um + w * 0.24, 0.5, top + rise + 1.8, top + rise + 2.1, TRIM);
  }
  // Sign band above the shop window.
  const band = pick(SIGN, k(3));
  lit(parts.plain, band, 1.2, () => f.box(parts.plain, 0.6, -0.15, w - 0.6, 0, SHOP_STOREY_M - 0.1, SHOP_STOREY_M + 0.9, band));
}

/** Glass pavilion: glass walls under a thin roof that floats out past them. */
export function pavilion(L: Lot) {
  const { parts, f, w, d, t } = L;
  const k = knob(t);
  const h = SHOP_STOREY_M;
  f.walls(parts.glass, 1, 1, w - 1, d - 1, 0, h, new THREE.Color(1, 1, 1), BAY.glass, h);
  const roof = k(1) < 0.5 ? TRIM : flatRoof(t);
  f.slab(parts.plain, -1, -1.5, w + 1, d + 1, h, h + 0.35, roof);
  for (const u of [-0.6, w + 0.4]) for (const v of [-1.1, d + 0.4]) f.box(parts.plain, u, v, u + 0.2, v + 0.2, 0, h, STEEL);
  door(parts, f, w / 2, 1, 2, 2.6, ENTRANCE);
}

/**
 * Barrel-vaulted hangar: low side walls under a curved corrugated roof,
 * its arched end to the street with big sliding doors.
 */
export function hangar(L: Lot) {
  const { parts, f, w, d, t } = L;
  const k = knob(t);
  const wall = pick(HANGAR, k(1));
  const eave = 3.5;
  const r = w / 2;
  const rise = Math.min(r, 9);
  f.walls(parts.shed, 0, 0, w, d, 0, eave, wall, BAY.shed, eave);
  const n = 12;
  const arc = (i: number): [number, number] => {
    const a = Math.PI - (i / n) * Math.PI;
    return [r + r * Math.cos(a), eave + rise * Math.sin(a)];
  };
  for (let i = 0; i < n; i++) {
    const [u0, y0] = arc(i);
    const [u1, y1] = arc(i + 1);
    const nu = -(y1 - y0);
    const ny = u1 - u0;
    f.face(parts.plain, [[u0, 0, y0], [u1, 0, y1], [u1, d, y1], [u0, d, y0]], wall.clone().multiplyScalar(0.92), [nu, 0, ny]);
    // Arched end walls.
    f.face(parts.plain, [[r, 0, eave], [u0, 0, y0], [u1, 0, y1]], wall, [0, -1, 0]);
    f.face(parts.plain, [[r, d, eave], [u0, d, y0], [u1, d, y1]], wall, [0, 1, 0]);
  }
  f.face(parts.plain, [[w * 0.2, -0.06, 0], [w * 0.8, -0.06, 0], [w * 0.8, -0.06, eave + rise * 0.55], [w * 0.2, -0.06, eave + rise * 0.55]], GARAGE_DOOR, [0, -1, 0]);
}

/**
 * Brick mill: a long brick building of tall storeys, a glazed monitor
 * along its ridge and a tall chimney.
 */
export function mill(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(MILL_BRICK, k(1));
  const storey = 4.5;
  const top = Math.max(2, floors + 1) * storey;
  f.walls(parts.brick, 0, 0, w, d, 0, top, wall, BAY.brick * 1.3, storey);
  const ridge = gable(parts, f, 0, 0, w, d, top, pick(HOUSE_ROOF, k(2)), wall, true, 0.25);
  // Monitor: a raised glazed strip along the ridge.
  const vm = d / 2;
  f.walls(parts.office, w * 0.1, vm - 1.5, w * 0.9, vm + 1.5, ridge - 1.2, ridge + 1.2, new THREE.Color(1, 1, 1), BAY.office, 2.4);
  f.top(parts.plain, w * 0.1 - 0.3, vm - 1.8, w * 0.9 + 0.3, vm + 1.8, ridge + 1.2, GLAZING);
  // A chimney at the back corner on some, inside the lot.
  if (k(3) < 0.5) prism(parts.plain, f, w - 1.8, d - 1.8, 0.9, 0, top + 12, wall, 8);
  f.face(parts.plain, [[w * 0.4, -0.06, 0], [w * 0.6, -0.06, 0], [w * 0.6, -0.06, 4], [w * 0.4, -0.06, 4]], GARAGE_DOOR, [0, -1, 0]);
}

/**
 * Classical civic building: a temple front of columns and a pediment on a
 * flight of steps, in front of a stone hall with a low roof.
 */
export function templeFront(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(LIMESTONE, k(1));
  const storey = STOREY_M * 1.4;
  const top = Math.max(2, floors) * storey;
  const pv = Math.min(6, d * 0.25); // portico depth
  f.walls(parts.stone, 0, pv, w, d, 0, top, wall, BAY.stone * 1.3, storey);
  hipRoof(parts.plain, f.shifted(0, pv), w, d - pv, top + 1.2, Math.min(w, d) * 0.12, pick(LEAD, k(2)));
  f.walls(parts.plain, 0, pv, w, d, top, top + 1.2, wall);
  // Steps, columns, entablature and pediment.
  const pw = Math.min(w, Math.max(12, w * 0.6));
  const [a, b] = [(w - pw) / 2, (w + pw) / 2];
  for (let s = 0; s < 3; s++) f.box(parts.plain, a - 0.6 * (3 - s), -0.6 * (3 - s), b + 0.6 * (3 - s), pv, s * 0.3, (s + 1) * 0.3, wall);
  const cols = Math.max(4, Math.round(pw / 3)) + (Math.round(pw / 3) % 2);
  for (let i = 0; i < cols; i++) {
    const u = a + 0.6 + (i * (pw - 1.2)) / (cols - 1);
    prism(parts.plain, f, u, 0.6, 0.45, 0.9, top, wall, 10, false);
  }
  f.slab(parts.plain, a, 0, b, pv, top, top + 1.2, wall);
  gable(parts, f, a, 0, b, pv + 0.5, top + 1.2, pick(LEAD, k(2)), wall, true, 0.22);
  door(parts, f, w / 2, pv, 2.4, 4.2, pick(DOOR, k(3)));
}

/** Domed hall: a stone block with a drum and dome rising from its middle. */
export function domedHall(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const wall = pick(LIMESTONE, k(1));
  const storey = STOREY_M * 1.4;
  const top = Math.max(2, floors) * storey;
  f.walls(parts.stone, 0, 0, w, d, 0, top, wall, BAY.stone * 1.3, storey);
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  f.walls(parts.plain, -0.3, -0.3, w + 0.3, d + 0.3, top, top + 1.4, wall); // balustrade
  const r = Math.min(w, d) * 0.24;
  const color = pick(LEAD, k(2));
  prism(parts.stone, f, w / 2, d / 2, r, top, top + r * 0.7, wall, 16, false);
  dome(parts.plain, f, w / 2, d / 2, r * 1.04, top + r * 0.7, r * 1.1, color);
  prism(parts.plain, f, w / 2, d / 2, r * 0.18, top + r * 1.75, top + r * 2.1, wall, 8);
  dome(parts.plain, f, w / 2, d / 2, r * 0.2, top + r * 2.1, r * 0.25, color, 8, 3);
  door(parts, f, w / 2, 0, 3, 4.4, pick(DOOR, k(3)));
}

/**
 * Contemporary civic building: a long glass hall under a solid upper
 * volume that cantilevers out over the entrance.
 */
export function contemporaryCivic(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const clad = pick(CORTEN, k(1));
  const g = STOREY_M * 2;
  f.walls(parts.glass, 0, 3, w * 0.9, d, 0, g, new THREE.Color(1, 1, 1), BAY.glass, STOREY_M);
  f.top(parts.plain, 0, 3, w * 0.9, d, g, flatRoof(t));
  // A solid volume on top, cantilevered 6 m over the entrance, its roof
  // sloping up toward the street.
  const a = w * 0.25;
  const [v0, v1] = [-6, d * 0.85];
  const back = g + Math.max(1, floors - 1) * STOREY_M * 1.3;
  const front = back + 4;
  const dark = clad.clone().multiplyScalar(0.75);
  f.face(parts.plain, [[a, v0, g], [w, v0, g], [w, v0, front], [a, v0, front]], clad, [0, -1, 0]);
  f.face(parts.plain, [[a, v1, g], [w, v1, g], [w, v1, back], [a, v1, back]], clad, [0, 1, 0]);
  f.face(parts.plain, [[a, v0, g], [a, v1, g], [a, v1, back], [a, v0, front]], dark, [-1, 0, 0]);
  f.face(parts.plain, [[w, v0, g], [w, v1, g], [w, v1, back], [w, v0, front]], dark, [1, 0, 0]);
  f.face(parts.plain, [[a, v0, front], [w, v0, front], [w, v1, back], [a, v1, back]], dark, [0, 0.2, 1]);
  f.under(parts.plain, a, v0, w, 3, g, dark);
  // A slot of glass cut across its face.
  f.box(parts.glass, a + (w - a) * 0.15, v0 - 0.08, w - 1.5, v0, g + 1.5, g + 4, new THREE.Color(1, 1, 1));
  // Columns under the overhang and a broad entrance.
  for (const u of [a + 1, w - 1]) prism(parts.plain, f, u, v0 + 1, 0.3, 0, g, PAVING, 8, false);
  door(parts, f, w * 0.55, 3, 4, 3, ENTRANCE);
}

/**
 * Yokocho izakaya: a narrow bar or eatery in a lane, as in Tokyo's
 * Omoide Yokocho. A dark timber front with a lit sliding door behind a
 * noren curtain, a shallow eave, red paper lanterns under it, a vertical
 * sign board and plain rendered floors above. Everything that hangs over
 * the paving stays within 0.8 m of the wall, so a 4 m lane stays open.
 */
export function izakaya(L: Lot) {
  const { parts, f, w, d, floors, t } = L;
  const k = knob(t);
  const timber = pick(IZAKAYA_TIMBER, k(1));
  const ground = 3;
  f.walls(parts.plain, 0, 0, w, d, 0, ground, timber);
  // A lit sliding door and a window beside it, in the front wall.
  const dw = Math.min(2.4, w * 0.4);
  const du = k(2) < 0.5 ? 0.6 : w - 0.6 - dw;
  lit(parts.plain, SHOJI, 0.9, () => {
    f.face(parts.plain, [[du, -0.04, 0.1], [du + dw, -0.04, 0.1], [du + dw, -0.04, 2.3], [du, -0.04, 2.3]], SHOJI, [0, -1, 0]);
  const [wu0, wu1] = du < w / 2 ? [du + dw + 0.6, w - 0.6] : [0.6, du - 0.6];
    if (wu1 - wu0 > 0.8) f.face(parts.plain, [[wu0, -0.04, 1], [wu1, -0.04, 1], [wu1, -0.04, 2.2], [wu0, -0.04, 2.2]], SHOJI, [0, -1, 0]);
  });
  // The noren: a short split curtain across the top of the doorway.
  const noren = pick(NOREN, k(3));
  const strips = Math.max(2, Math.round(dw / 0.6));
  for (let i = 0; i < strips; i++) {
    const [u0, u1] = [du + (dw * i) / strips + 0.03, du + (dw * (i + 1)) / strips - 0.03];
    f.face(parts.plain, [[u0, -0.12, 1.55], [u1, -0.12, 1.55], [u1, -0.12, 2.3], [u0, -0.12, 2.3]], noren, [0, -1, 0]);
  }
  // A shallow eave over the shopfront.
  f.face(parts.plain, [[0, 0, ground + 0.15], [w, 0, ground + 0.15], [w, -0.8, ground - 0.15], [0, -0.8, ground - 0.15]], EAVE, [0, -1, 1]);
  f.under(parts.plain, 0, -0.8, w, 0, ground - 0.16, EAVE);
  // Red paper lanterns hung from the eave, either side of the door.
  const lantern = pick(LANTERN, k(4));
  for (const u of [Math.max(0.3, du - 0.35), Math.min(w - 0.3, du + dw + 0.35)]) {
    lit(parts.plain, lantern, 2, () => prism(parts.plain, f, u, -0.45, 0.22, 2.0, 2.65, lantern, 8, true));
    f.box(parts.plain, u - 0.02, -0.47, u + 0.02, -0.43, 2.65, ground - 0.15, EAVE);
  }
  // Floors above, with a vertical sign board standing out from the wall.
  const top = ground + (floors - 1) * STOREY_M;
  if (floors > 1) f.walls(parts.flat, 0, 0, w, d, ground, top, pick(IZAKAYA_UPPER, k(5)), BAY.flat, STOREY_M);
  const sign = pick(SIGN, k(6));
  const su = k(7) < 0.5 ? 0.25 : w - 0.4;
  lit(parts.plain, sign, 1.4, () => f.box(parts.plain, su, -0.75, su + 0.15, -0.05, ground + 0.3, Math.max(ground + 2.2, top - 0.4), sign));
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  f.walls(parts.plain, 0, 0, w, d, top, top + 0.5, pick(IZAKAYA_UPPER, k(5)));
  // An air-conditioning unit or two on the roof.
  for (let i = 0; i < 1 + Math.floor(k(8) * 2); i++) f.box(parts.plain, 0.5 + i * 1.2, d - 2, 1.3 + i * 1.2, d - 1.3, top, top + 0.7, STEEL);
}
