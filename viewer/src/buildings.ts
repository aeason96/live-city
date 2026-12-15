// Buildings drawn so their use is plain to see: homes as detached houses
// with yards, rows of houses or blocks of flats with balconies (by how many
// households they hold), shops with glass fronts and
// awnings, glass offices, workshops with sawtooth roofs, and civic
// buildings with green copper roofs. A home or office over shops gets a
// shop front on its ground floor.
//
// Each building stands on its lot: its front wall on the lot's front line,
// right behind the sidewalk, as wide as the lot, so neighbours stand wall
// to wall along the street. Detached houses stand back behind a yard. Draws the records it is given; no rules here.
import * as THREE from "three";
import { MeshBuilder, hash01, pick, type V3 } from "./mesh";

/**
 * Floats per building record: lot front edge x0, y0, x1, y1 (metres), lot
 * depth, footprint m², floors, floor m² per use (5), and the day it went up.
 */
export const STRIDE = 13;
/** Index of the day a building went up, within its record. */
export const BUILT_DAY = 12;
const STOREY_M = 3.2;
const SHOP_STOREY_M = 4.2;

const HOUSING = 0;
const RETAIL = 1;
const OFFICE = 2;
const WORKSHOP = 3;
const CIVIC = 4;

const hex = (cs: number[]) => cs.map((c) => new THREE.Color(c));
const HOUSE_WALL = hex([0xf1e6d2, 0xe9d6b6, 0xf4f0e8, 0xdcc0a0, 0xc98c6c, 0xe3d3bb, 0xd6dccf, 0xe8c9a8]);
const HOUSE_ROOF = hex([0x8e4b3a, 0x6f4a3c, 0x59606a, 0x9c5d44, 0x4f5358]);
const FLAT_WALL = hex([0xd8c4a8, 0xc39f83, 0xb2664c, 0xe6dccb, 0xa97b69, 0xcfc8bc, 0xe2cfa5, 0xbfa58c]);
const SHOP_WALL = hex([0xf3e7d1, 0xece4d6, 0xf4d8b2, 0xe0e6e9]);
const AWNING = hex([0xb83a2e, 0x227a4a, 0x2a6aa0, 0xd08a1c, 0x7b3f8e, 0x2b8a8a]);
const OFFICE_WALL = hex([0xd0dce8, 0xbccbdb, 0xdfe3e8, 0xc4d6d6]);
const SHED_WALL = hex([0xbab4a7, 0xa9adab, 0xc4b79c, 0x9fa9a2, 0xb9a48c]);
const CIVIC_WALL = new THREE.Color(0xece6d8);
const COPPER = new THREE.Color(0x5c9a85);
const FLAT_ROOFS = hex([0x85878a, 0x9a968f, 0x74777a, 0xa6a39b]);
const ROOF_UNIT = new THREE.Color(0xa3a6a9);
const GLAZING = new THREE.Color(0x4d6170);
const SHED_ROOF = new THREE.Color(0x8e9396);
const CHIMNEY = new THREE.Color(0x8c6a58);
const PLINTH = new THREE.Color(0xa59c8c);
const DOOR = hex([0x3b2a20, 0x7a2e2a, 0x23395b, 0x2f4f3a, 0xe8e2d4, 0x5a5f66, 0x8a5a2b]);
const LAWN = hex([0x7e9f5a, 0x8aa863, 0x73955a]);
const HEDGE = new THREE.Color(0x4f6e3c);
const DRIVE = new THREE.Color(0x77736c);
const PAVING = new THREE.Color(0xc9c2b4);
const GARAGE_DOOR = new THREE.Color(0xdcdad4);
const ENTRANCE = new THREE.Color(0x2b3640);
/** Floor m² of one home, as the simulation counts them (land::Use::Housing). */
const HOME_M2 = 75;

/** Every colour list buildings pick from, by what it colours. */
export const PALETTES: Record<string, THREE.Color[]> = {
  "House walls": HOUSE_WALL,
  "House roofs": HOUSE_ROOF,
  "Flat walls": FLAT_WALL,
  "Shop walls": SHOP_WALL,
  Awnings: AWNING,
  "Office walls": OFFICE_WALL,
  "Workshop walls": SHED_WALL,
  "Flat roofs": FLAT_ROOFS,
  "Civic walls and copper": [CIVIC_WALL, COPPER],
  "Front doors": DOOR,
  Lawns: LAWN,
};

type Facade = "house" | "flat" | "office" | "shop" | "shed" | "plain";
type Parts = Record<Facade, MeshBuilder>;

/** Window bay width (m) for each facade texture. */
const BAY: Record<Facade, number> = { house: 3.2, flat: 3.6, office: 3, shop: 5, shed: 4, plain: 0 };

/**
 * A building's own frame on its lot: u runs along the street from the
 * lot's front corner, v runs back from the street, y is up.
 */
class Frame {
  constructor(
    private ox: number,
    private oz: number,
    private ux: number,
    private uz: number,
    private vx: number,
    private vz: number,
  ) {}

  /** The same lot seen from its other end: u runs back from `w` to 0. */
  mirrored(w: number): Frame {
    const [ox, , oz] = this.at(w, 0);
    return new Frame(ox, oz, -this.ux, -this.uz, this.vx, this.vz);
  }

  at(u: number, v: number, y = 0): V3 {
    return [this.ox + this.ux * u + this.vx * v, y, this.oz + this.uz * u + this.vz * v];
  }

  /** A scene direction from a direction in the frame. */
  dir(du: number, dv: number, dy = 0): V3 {
    return [this.ux * du + this.vx * dv, dy, this.uz * du + this.vz * dv];
  }

  /**
   * A wall from (u0, v0) to (u1, v1) between heights y0 and y1, facing
   * `out` (a direction in the frame), with windows from its facade.
   */
  wall(b: MeshBuilder, u0: number, v0: number, u1: number, v1: number, y0: number, y1: number, color: THREE.Color, out: [number, number], bay = 0, storey = 0) {
    let [a, c] = [this.at(u0, v0), this.at(u1, v1)];
    const o = this.dir(out[0], out[1]);
    // MeshBuilder.wall faces (-dz, dx) of its direction; swap ends if needed.
    if (-(c[2] - a[2]) * o[0] + (c[0] - a[0]) * o[2] < 0) [a, c] = [c, a];
    b.wall(a[0], a[2], c[0], c[2], y0, y1, color, bay, storey);
  }

  /** The four walls of a box from u0..u1 and v0..v1. */
  walls(b: MeshBuilder, u0: number, v0: number, u1: number, v1: number, y0: number, y1: number, color: THREE.Color, bay = 0, storey = 0, front?: MeshBuilder, frontColor?: THREE.Color) {
    // The street-facing wall can use its own facade (a shop front).
    this.wall(front ?? b, u0, v0, u1, v0, y0, y1, frontColor ?? color, [0, -1], front ? BAY.shop : bay, front ? SHOP_STOREY_M : storey);
    this.wall(b, u1, v0, u1, v1, y0, y1, color, [1, 0], bay, storey);
    this.wall(b, u1, v1, u0, v1, y0, y1, color, [0, 1], bay, storey);
    this.wall(b, u0, v1, u0, v0, y0, y1, color, [-1, 0], bay, storey);
  }

  /** A flat roof or floor over u0..u1, v0..v1 at height y. */
  top(b: MeshBuilder, u0: number, v0: number, u1: number, v1: number, y: number, color: THREE.Color) {
    b.face([this.at(u0, v0, y), this.at(u1, v0, y), this.at(u1, v1, y), this.at(u0, v1, y)], color, [0, 1, 0]);
  }

  box(b: MeshBuilder, u0: number, v0: number, u1: number, v1: number, y0: number, y1: number, color: THREE.Color) {
    this.walls(b, u0, v0, u1, v1, y0, y1, color);
    this.top(b, u0, v0, u1, v1, y1, color);
  }

  /** A polygon of points in the frame, facing `out` (in the frame, with y). */
  face(b: MeshBuilder, pts: [number, number, number][], color: THREE.Color, out: [number, number, number]) {
    b.face(pts.map(([u, v, y]) => this.at(u, v, y)), color, this.dir(out[0], out[1], out[2]));
  }
}

/**
 * Builds every building into a few merged meshes, one per facade texture.
 * `toScene` maps simulation metres to scene x/z.
 */
export function buildBuildings(
  records: Float32Array,
  toScene: (x: number, y: number) => [number, number],
  ground: (x: number, y: number) => number = () => 0,
): THREE.Group {
  const parts: Parts = {
    house: new MeshBuilder(),
    flat: new MeshBuilder(),
    office: new MeshBuilder(),
    shop: new MeshBuilder(),
    shed: new MeshBuilder(),
    plain: new MeshBuilder(),
  };
  const count = Math.floor(records.length / STRIDE);
  for (let i = 0; i < count; i++) {
    const r = i * STRIDE;
    const [x0, y0, x1, y1, lotDepth, footprint] = records.subarray(r, r + 6);
    const width = Math.hypot(x1 - x0, y1 - y0);
    if (width < 1 || lotDepth < 1) continue;
    // Along the street, and back from it (left of the front edge), in
    // simulation metres; then both into the scene.
    const [ux, uy] = [(x1 - x0) / width, (y1 - y0) / width];
    const [vx, vy] = [-uy, ux];
    const [ox, oz] = toScene(x0, y0);
    const [ax, az] = toScene(x0 + ux, y0 + uy);
    const [bx, bz] = toScene(x0 + vx, y0 + vy);
    const f = new Frame(ox, oz, ax - ox, az - oz, bx - ox, bz - oz);
    const depth = Math.min(lotDepth, Math.max(6, footprint / width));
    const floors = Math.max(1, Math.round(records[r + 6]));
    const uses = Array.from(records.subarray(r + 7, r + 12));
    // On a slope the ground floor is at street level, at the front door;
    // where the ground falls away behind, a stone plinth carries it.
    const at = (u: number, v: number) => ground(x0 + ux * u + vx * v, y0 + uy * u + vy * v);
    const base = at(width / 2, 0);
    const foot = Math.min(at(0, 0), at(width, 0), at(0, depth), at(width, depth));
    for (const b of Object.values(parts)) b.lift = base;
    if (base - foot > 0.3) f.walls(parts.plain, 0, 0, width, depth, foot - base - 0.5, 0, PLINTH);
    building(parts, f, width, depth, floors, uses, hash01(x0, y0), lotDepth, footprint);
  }
  const group = new THREE.Group();
  for (const facade of Object.keys(parts) as Facade[]) {
    const b = parts[facade];
    if (b.vertexCount === 0) continue;
    const mesh = new THREE.Mesh(b.geometry(), material(facade));
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    group.add(mesh);
  }
  return group;
}

function building(parts: Parts, f: Frame, w: number, d: number, floors: number, uses: number[], t: number, lotDepth: number, footprint: number) {
  const total = uses.reduce((a, b) => a + b, 0) || 1;
  const main = uses.indexOf(Math.max(...uses));
  // Shops on the ground floor of a taller home or office building: at
  // least a fifth of a ground floor's space is retail.
  const shopsBelow = main !== RETAIL && floors >= 2 && uses[RETAIL] >= 0.2 * w * d && uses[RETAIL] / total < 0.6;
  const k = (n: number) => hash01(t * 1000, n);

  switch (main) {
    case HOUSING: {
      // How the homes are arranged follows how many there are: one or two
      // make a detached house, a few side by side a row of houses with a
      // door each, more a block of flats with a shared entrance.
      const homes = uses[HOUSING] / HOME_M2;
      const row = Math.max(1, Math.min(Math.floor(w / 4.5), Math.round(homes)));
      if (!shopsBelow && floors <= 2 && homes <= 2.5 && w >= 10) detached(parts, f, w, lotDepth, footprint, floors, t);
      else if (!shopsBelow && floors <= 3 && homes / row <= 1.6) townhouse(parts, f, w, d, floors, row, t);
      else flats(parts, f, w, d, floors, shopsBelow, t);
      break;
    }
    case RETAIL:
      shop(parts, f, w, d, floors, t);
      break;
    case OFFICE: {
      const wall = pick(OFFICE_WALL, k(1));
      const base = shopsBelow ? shopFront(parts, f, w, d, t, wall) : 0;
      const top = base + (floors - (shopsBelow ? 1 : 0)) * STOREY_M;
      f.walls(parts.office, 0, 0, w, d, base, top, wall, BAY.office, STOREY_M);
      f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
      roofUnits(parts.plain, f, w, d, top, k(2));
      break;
    }
    case WORKSHOP:
      workshop(parts, f, w, d, floors, t);
      break;
    case CIVIC:
    default:
      civic(parts, f, w, d, floors);
  }
}

/**
 * A pitched roof over u0..u1, v0..v1 from height `top`, with gable ends.
 * Its ridge runs along the street (`alongU`) or back from it. Returns the
 * ridge height.
 */
function gable(parts: Parts, f: Frame, u0: number, v0: number, u1: number, v1: number, top: number, roof: THREE.Color, wall: THREE.Color, alongU: boolean, pitch = 0.35): number {
  const o = 0.3;
  const b = parts.plain;
  if (alongU) {
    const vm = (v0 + v1) / 2;
    const ridge = top + Math.min((v1 - v0) * pitch, 4.5);
    f.face(b, [[u0 - o, v0 - o, top], [u1 + o, v0 - o, top], [u1 + o, vm, ridge], [u0 - o, vm, ridge]], roof, [0, -1, 1]);
    f.face(b, [[u0 - o, v1 + o, top], [u1 + o, v1 + o, top], [u1 + o, vm, ridge], [u0 - o, vm, ridge]], roof, [0, 1, 1]);
    f.face(b, [[u0, v0, top], [u0, v1, top], [u0, vm, ridge]], wall, [-1, 0, 0]);
    f.face(b, [[u1, v0, top], [u1, v1, top], [u1, vm, ridge]], wall, [1, 0, 0]);
    return ridge;
  }
  const um = (u0 + u1) / 2;
  const ridge = top + Math.min((u1 - u0) * pitch, 4.5);
  f.face(b, [[u0 - o, v0 - o, top], [u0 - o, v1 + o, top], [um, v1 + o, ridge], [um, v0 - o, ridge]], roof, [-1, 0, 1]);
  f.face(b, [[u1 + o, v0 - o, top], [u1 + o, v1 + o, top], [um, v1 + o, ridge], [um, v0 - o, ridge]], roof, [1, 0, 1]);
  f.face(b, [[u0, v0, top], [u1, v0, top], [um, v0, ridge]], wall, [0, -1, 0]);
  f.face(b, [[u0, v1, top], [u1, v1, top], [um, v1, ridge]], wall, [0, 1, 0]);
  return ridge;
}

/** A door in the street-facing wall at v, centred on u, with a step. */
function door(parts: Parts, f: Frame, u: number, v: number, width: number, height: number, color: THREE.Color) {
  const h = width / 2;
  f.face(parts.plain, [[u - h, v - 0.06, 0.15], [u + h, v - 0.06, 0.15], [u + h, v - 0.06, height], [u - h, v - 0.06, height]], color, [0, -1, 0]);
  f.box(parts.plain, u - h - 0.25, v - 0.6, u + h + 0.25, v, 0, 0.15, PAVING);
}

/** A flat patch of ground (lawn, drive, path) just above the lot. */
function patch(parts: Parts, f: Frame, u0: number, v0: number, u1: number, v1: number, y: number, color: THREE.Color) {
  if (u1 - u0 > 0.05 && v1 - v0 > 0.05) f.top(parts.plain, u0, v0, u1, v1, y, color);
}

/**
 * A detached house for one or two households, set back behind a front
 * yard: a main block with its ridge along the street, often a wing with a
 * gable to the street, a porch over the front door, a driveway down one
 * side and on some a garage.
 */
function detached(parts: Parts, frame: Frame, w: number, lotD: number, fp: number, floors: number, t: number) {
  const k = (n: number) => hash01(t * 1000, n);
  // Lay it out with the drive on the left, then mirror half of them.
  const f = k(1) < 0.5 ? frame : frame.mirrored(w);
  const m = 0.8;
  const drive = 3;
  const hu0 = m + drive + 0.4;
  const hw = Math.min(w - m - hu0, Math.max(6, Math.sqrt(fp * 1.4)));
  const hu1 = hu0 + hw;
  const hd = Math.min(Math.max(6, fp / hw), lotD * 0.5);
  const v0 = Math.min(7, Math.max(3, lotD - hd - 8)); // front yard depth
  const v1 = v0 + hd;
  const top = floors * STOREY_M;
  const wall = pick(HOUSE_WALL, k(2));
  const roof = pick(HOUSE_ROOF, k(3));

  // Ground: lawn, the drive and a path to the door.
  patch(parts, f, 0, 0, w, v1 + 2, 0.03, pick(LAWN, k(4)));
  const garage = k(5) < 0.55;
  patch(parts, f, m, 0, m + drive, v0 + (garage ? 0.5 : 6), 0.06, DRIVE);

  // Main block, ridge along the street.
  f.walls(parts.house, hu0, v0, hu1, v1, 0, top, wall, BAY.house, STOREY_M);
  const ridge = gable(parts, f, hu0, v0, hu1, v1, top, roof, wall, true);

  // A wing stepping forward on the far side, gable to the street.
  const wing = k(6) < 0.7 && hw >= 7.5;
  const ww = hw * (0.38 + 0.12 * k(7));
  if (wing) {
    const wtop = floors === 2 && k(8) < 0.4 ? STOREY_M : top;
    const wv0 = v0 - 1.8 - 1.2 * k(9);
    f.walls(parts.house, hu1 - ww, wv0, hu1, v0 + hd * 0.6, 0, wtop, wall, BAY.house, STOREY_M);
    gable(parts, f, hu1 - ww, wv0, hu1, v0 + hd * 0.6, wtop, roof, wall, false, 0.45);
  }

  // Front door under a porch roof, between the drive and the wing.
  const du = hu0 + ((wing ? hu1 - ww : hu1) - hu0) * (wing ? 0.5 : 0.3 + 0.4 * k(10));
  door(parts, f, du, v0, 1, 2.2, pick(DOOR, k(11)));
  f.face(parts.plain, [[du - 1.2, v0, 2.7], [du + 1.2, v0, 2.7], [du + 1.2, v0 - 1.5, 2.45], [du - 1.2, v0 - 1.5, 2.45]], roof, [0, -1, 1]);
  patch(parts, f, du - 0.6, 0, du + 0.6, v0 - 0.6, 0.06, PAVING);

  if (garage) {
    const gv1 = v0 + 6.5;
    f.walls(parts.plain, m, v0 + 0.5, m + drive + 0.3, gv1, 0, 3, wall);
    f.top(parts.plain, m - 0.2, v0 + 0.3, m + drive + 0.5, gv1, 3, flatRoof(t));
    f.face(parts.plain, [[m + 0.3, v0 + 0.44, 0.05], [m + drive - 0.1, v0 + 0.44, 0.05], [m + drive - 0.1, v0 + 0.44, 2.3], [m + 0.3, v0 + 0.44, 2.3]], GARAGE_DOOR, [0, -1, 0]);
  }
  // A hedge along the street on some, with a gap for the path.
  if (k(12) < 0.5) {
    f.box(parts.plain, m + drive + 0.3, 0.3, du - 0.8, 0.9, 0, 0.9, HEDGE);
    f.box(parts.plain, du + 0.8, 0.3, w - 0.3, 0.9, 0, 0.9, HEDGE);
  }
  if (k(13) < 0.4) f.box(parts.plain, hu0 + 0.8, v0 + hd * 0.6, hu0 + 1.6, v0 + hd * 0.6 + 0.8, top, ridge + 0.8, CHIMNEY);
}

/**
 * A row of `n` houses side by side filling the lot's width, each with its
 * own colours, roof and front door. Some turn a gable to the street.
 */
function townhouse(parts: Parts, f: Frame, w: number, d: number, floors: number, n: number, t: number) {
  const hw = w / n;
  for (let i = 0; i < n; i++) {
    const k = hash01(t * 1000, i);
    const u0 = i * hw;
    const u1 = u0 + hw;
    const top = Math.max(1, floors - (hash01(k, 3) < 0.2 ? 1 : 0)) * STOREY_M;
    const wall = pick(HOUSE_WALL, hash01(k, 1));
    const roof = pick(HOUSE_ROOF, hash01(k, 2));
    const hd = Math.min(d, 12);
    f.walls(parts.house, u0, 0, u1, hd, 0, top, wall, BAY.house, STOREY_M);
    const front = hw >= 6 && hash01(k, 6) < 0.3;
    const ridge = gable(parts, f, u0, 0, u1, hd, top, roof, wall, !front, front ? 0.5 : 0.35);
    // The door to one side, alternating along the row.
    const du = (i + hash01(k, 7)) % 2 < 1 ? u0 + Math.min(1.2, hw * 0.25) : u1 - Math.min(1.2, hw * 0.25);
    door(parts, f, du, 0, 1, 2.2, pick(DOOR, hash01(k, 4)));
    if (hash01(k, 5) < 0.4) f.box(parts.plain, u1 - 1.6, hd * 0.3, u1 - 0.8, hd * 0.3 + 0.8, top, ridge + 1, CHIMNEY);
  }
}

/**
 * A block of flats: balconied windows and a shared entrance. Up to three
 * storeys it has a hipped roof; taller, a flat roof with a cornice and
 * roof plant.
 */
function flats(parts: Parts, f: Frame, w: number, d: number, floors: number, shopsBelow: boolean, t: number) {
  const wall = pick(FLAT_WALL, hash01(t, 1));
  const base = shopsBelow ? shopFront(parts, f, w, d, t, wall) : 0;
  const top = base + (floors - (shopsBelow ? 1 : 0)) * STOREY_M;
  f.walls(parts.flat, 0, 0, w, d, base, top, wall, BAY.flat, STOREY_M);
  if (!shopsBelow) {
    const u = w * (0.3 + 0.4 * hash01(t, 7));
    door(parts, f, u, 0, 1.8, 2.6, ENTRANCE);
    f.box(parts.plain, u - 1.6, -1.4, u + 1.6, 0, 2.9, 3.1, wall.clone().multiplyScalar(0.8));
  }
  if (floors <= 3 && !shopsBelow) {
    hipRoof(parts.plain, f, w, d, top, Math.min(w, d) * 0.3, pick(HOUSE_ROOF, hash01(t, 8)));
    return;
  }
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  // A cornice so the roofline reads.
  f.walls(parts.plain, -0.2, -0.3, w + 0.2, d, top, top + 0.6, wall.clone().multiplyScalar(0.85));
  roofUnits(parts.plain, f, w, d, top + 0.6, hash01(t, 2));
}

/** A shop or shopping hall: tall glass front, awning, flat roof. */
function shop(parts: Parts, f: Frame, w: number, d: number, floors: number, t: number) {
  const wall = pick(SHOP_WALL, hash01(t, 3));
  let roof = shopFront(parts, f, w, d, t, wall);
  if (floors > 1) {
    const top = roof + (floors - 1) * STOREY_M;
    f.walls(parts.flat, 0, 0, w, d, roof, top, wall, BAY.flat, STOREY_M);
    roof = top;
  }
  f.top(parts.plain, 0, 0, w, d, roof, flatRoof(t));
  f.walls(parts.plain, 0, 0, w, d, roof, roof + 1, wall);
  roofUnits(parts.plain, f, w, d, roof, hash01(t, 2));
}

/**
 * A ground floor with shop windows along the street, plain walls behind,
 * and an awning over the pavement. Returns the height of its top.
 */
function shopFront(parts: Parts, f: Frame, w: number, d: number, t: number, wall: THREE.Color): number {
  const top = SHOP_STOREY_M;
  f.walls(parts.flat, 0, 0, w, d, 0, top, wall, BAY.flat, SHOP_STOREY_M, parts.shop, pick(SHOP_WALL, hash01(t, 5)));
  const awning = pick(AWNING, hash01(t, 6));
  const inset = Math.min(0.6, w * 0.05);
  f.face(parts.plain, [[inset, 0, 3.3], [w - inset, 0, 3.3], [w - inset, -1.6, 2.7], [inset, -1.6, 2.7]], awning, [0, -1, 1]);
  return top;
}

/** A workshop or warehouse: a tall shed with a sawtooth roof and glazing. */
function workshop(parts: Parts, f: Frame, w: number, d: number, floors: number, t: number) {
  const wall = pick(SHED_WALL, hash01(t, 1));
  const eave = Math.max(6, floors * 4);
  f.walls(parts.shed, 0, 0, w, d, 0, eave, wall, BAY.shed, eave);
  // Teeth run along the street; each rises toward the street with glazing
  // on its steep side.
  const teeth = Math.max(1, Math.round(d / 8));
  const step = d / teeth;
  const rise = 3;
  for (let i = 0; i < teeth; i++) {
    const [va, vb] = [i * step, (i + 1) * step];
    f.face(parts.plain, [[0, va, eave + rise], [w, va, eave + rise], [w, vb, eave], [0, vb, eave]], SHED_ROOF, [0, 1, 1]);
    f.face(parts.plain, [[0, va, eave], [w, va, eave], [w, va, eave + rise], [0, va, eave + rise]], GLAZING, [0, -1, 0]);
    f.face(parts.plain, [[0, va, eave], [0, vb, eave], [0, va, eave + rise]], wall, [-1, 0, 0]);
    f.face(parts.plain, [[w, va, eave], [w, vb, eave], [w, va, eave + rise]], wall, [1, 0, 0]);
  }
  if (hash01(t, 9) < 0.3) f.box(parts.plain, w - 3, d - 3, w - 1.6, d - 1.6, 0, eave + rise + 6, CHIMNEY);
}

/** A civic building: tall stone storeys and a green copper hipped roof. */
function civic(parts: Parts, f: Frame, w: number, d: number, floors: number) {
  const storey = STOREY_M * 1.3;
  const top = floors * storey;
  f.walls(parts.flat, 0, 0, w, d, 0, top, CIVIC_WALL, BAY.flat, storey);
  hipRoof(parts.plain, f, w, d, top, Math.min(w, d) * 0.35, COPPER);
}

/** A hipped roof `h` high over the whole of a w by d block. */
function hipRoof(b: MeshBuilder, f: Frame, w: number, d: number, top: number, h: number, color: THREE.Color) {
  const inset = Math.min(w, d) / 2;
  const ra: [number, number] = [Math.min(inset, w / 2), d / 2];
  const rb: [number, number] = [Math.max(w - inset, w / 2), d / 2];
  f.face(b, [[0, 0, top], [w, 0, top], [rb[0], rb[1], top + h], [ra[0], ra[1], top + h]], color, [0, -1, 1]);
  f.face(b, [[w, d, top], [0, d, top], [ra[0], ra[1], top + h], [rb[0], rb[1], top + h]], color, [0, 1, 1]);
  f.face(b, [[0, d, top], [0, 0, top], [ra[0], ra[1], top + h]], color, [-1, 0, 1]);
  f.face(b, [[w, 0, top], [w, d, top], [rb[0], rb[1], top + h]], color, [1, 0, 1]);
}

/** A flat roof's colour, varied per building. */
function flatRoof(t: number): THREE.Color {
  return pick(FLAT_ROOFS, hash01(t, 11));
}

/** A few plant boxes on a flat roof. */
function roofUnits(b: MeshBuilder, f: Frame, w: number, d: number, y: number, t: number) {
  const n = Math.floor(t * 3);
  for (let k = 0; k < n; k++) {
    const s = Math.min(1 + 2 * hash01(t, k, 1), w / 4, d / 4);
    const u = s + 1 + hash01(t, k, 2) * Math.max(0, w - 2 * s - 2);
    const v = s + 1 + hash01(t, k, 3) * Math.max(0, d - 2 * s - 2);
    f.box(b, u - s, v - s, u + s, v + s, y, y + 1.2 + hash01(t, k, 4), ROOF_UNIT);
  }
}

const SCAFFOLD = new THREE.Color(0xb8bec4);
const NETTING = new THREE.Color(0x6f9a7a);
const CRANE = new THREE.Color(0xe0a91c);
const DIRT = new THREE.Color(0x9a8166);
const SLAB = new THREE.Color(0x8d8f91);

/**
 * A building going up: the finished building (cut off at `cut` as it
 * rises), scaffolding around it, a bare site under it and, on taller
 * buildings, a tower crane. Heights are scene y.
 */
export class Site {
  readonly group = new THREE.Group();
  /** Keeps what is below the plane's height: the building built so far. */
  private plane = new THREE.Plane(new THREE.Vector3(0, -1, 0), 0);
  private scaffold: THREE.Mesh;
  private slab: THREE.Mesh;
  private extras: THREE.Object3D[];
  private materials: THREE.Material[] = [];
  readonly base: number;
  readonly top: number;

  constructor(record: Float32Array, toScene: (x: number, y: number) => [number, number], ground: (x: number, y: number) => number) {
    const building = buildBuildings(record, toScene, ground);
    for (const m of building.children as THREE.Mesh[]) {
      const mat = (m.material as THREE.Material).clone();
      mat.clippingPlanes = [this.plane];
      mat.clipShadows = true;
      m.material = mat;
      this.materials.push(mat);
    }
    const [x0, y0, x1, y1, lotDepth, footprint] = record;
    const width = Math.max(1, Math.hypot(x1 - x0, y1 - y0));
    const [ux, uy] = [(x1 - x0) / width, (y1 - y0) / width];
    const [vx, vy] = [-uy, ux];
    const [ox, oz] = toScene(x0, y0);
    const [ax, az] = toScene(x0 + ux, y0 + uy);
    const [bx, bz] = toScene(x0 + vx, y0 + vy);
    const f = new Frame(ox, oz, ax - ox, az - oz, bx - ox, bz - oz);
    const depth = Math.min(lotDepth, Math.max(6, footprint / width));
    this.base = ground(x0 + ux * (width / 2), y0 + uy * (width / 2));
    this.top = new THREE.Box3().setFromObject(building).max.y;
    const floors = Math.max(1, Math.round(record[6]));

    // The bare lot, then scaffolding one unit high (stretched as it rises)
    // and a concrete slab marking the floor being built.
    const site = new MeshBuilder();
    site.lift = this.base + 0.08;
    f.top(site, 0, 0, width, lotDepth, 0, DIRT);
    if (floors >= 4) {
      // A tower crane at the back corner, its jib over the building.
      const h = this.top - this.base + 10;
      f.box(site, width - 1, depth + 1, width + 1, depth + 3, 0, h, CRANE);
      f.box(site, -width * 0.3, depth + 1.4, width + 6, depth + 2.6, h, h + 1.6, CRANE);
      f.box(site, width + 3, depth + 0.5, width + 6, depth + 3.5, h - 2, h, SLAB);
    }
    const lot = new THREE.Mesh(site.geometry(), new THREE.MeshLambertMaterial({ vertexColors: true }));
    lot.receiveShadow = lot.castShadow = true;

    const sc = new MeshBuilder();
    // One pole per 2.5 m bay; the texture stretches with the height.
    f.walls(sc, -1, -1, width + 1, depth + 1, 0, 1, SCAFFOLD, 2.5, 1);
    this.scaffold = new THREE.Mesh(sc.geometry(), scaffoldMaterial());
    this.scaffold.position.y = this.base;
    const sl = new MeshBuilder();
    f.top(sl, -0.4, -0.4, width + 0.4, depth + 0.4, 0, SLAB);
    this.slab = new THREE.Mesh(sl.geometry(), new THREE.MeshLambertMaterial({ vertexColors: true }));
    this.extras = [lot, this.scaffold, this.slab];
    this.group.add(building, ...this.extras);
    this.set(0);
  }

  /** Shows the building `progress` of the way up (0 bare site, 1 done). */
  set(progress: number) {
    const p = Math.min(1, Math.max(0, progress));
    const done = p >= 1;
    for (const o of this.extras) o.visible = !done;
    const cut = done ? Infinity : this.base + (this.top - this.base) * p;
    this.plane.constant = cut;
    // Scaffolding stays a storey ahead of the walls.
    const h = Math.max(0.01, Math.min(this.top + 1.5, cut + 2.5) - this.base);
    this.scaffold.scale.y = h;
    this.scaffold.visible = !done && p > 0;
    this.slab.position.y = cut + 0.05;
    this.slab.visible = !done && p > 0;
  }

  dispose() {
    this.group.traverse((o) => {
      if (o instanceof THREE.Mesh) o.geometry.dispose();
    });
    for (const m of this.materials) m.dispose();
  }
}

let scaffoldMat: THREE.Material | undefined;

/** Scaffold poles and green netting: see-through between the poles. */
function scaffoldMaterial(): THREE.Material {
  if (scaffoldMat) return scaffoldMat;
  const S = 64;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = S;
  const g = canvas.getContext("2d")!;
  g.fillStyle = `#${NETTING.getHexString()}66`;
  g.fillRect(0, 0, S, S);
  g.fillStyle = "#d9dde0";
  g.fillRect(0, 0, 6, S);
  const tex = new THREE.CanvasTexture(canvas);
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.colorSpace = THREE.SRGBColorSpace;
  scaffoldMat = new THREE.MeshLambertMaterial({ map: tex, transparent: true, side: THREE.DoubleSide, depthWrite: false });
  return scaffoldMat;
}

const materials = new Map<Facade, THREE.Material>();

/** One shared material per facade: vertex colours times a window texture. */
function material(facade: Facade): THREE.Material {
  let m = materials.get(facade);
  if (!m) {
    const map = facade === "plain" ? null : facadeTexture(facade);
    m = new THREE.MeshLambertMaterial({ vertexColors: true, map });
    materials.set(facade, m);
  }
  return m;
}

/**
 * A 128 px tile: one window bay by one storey, drawn on a canvas. White
 * where the wall is, so the building's colour shows through.
 */
function facadeTexture(facade: Facade): THREE.Texture {
  const S = 128;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = S;
  const g = canvas.getContext("2d")!;
  g.fillStyle = "#ffffff";
  g.fillRect(0, 0, S, S);
  const glass = (x: number, y: number, w: number, h: number) => {
    const grad = g.createLinearGradient(0, y, 0, y + h);
    grad.addColorStop(0, "#38485a");
    grad.addColorStop(1, "#5d7286");
    g.fillStyle = grad;
    g.fillRect(x, y, w, h);
  };
  // Canvas y runs down; texture v runs up, so the floor line is at the bottom.
  switch (facade) {
    case "house":
      glass(40, 30, 48, 58);
      g.fillStyle = "#f4f4f4";
      g.fillRect(62, 30, 4, 58); // mullion
      g.fillRect(36, 88, 56, 6); // sill
      break;
    case "flat":
      glass(30, 22, 68, 70);
      g.fillStyle = "#e9e9e9";
      g.fillRect(62, 22, 4, 70);
      // Balcony rail.
      g.fillStyle = "#c8c8c8";
      g.fillRect(18, 92, 92, 18);
      g.fillStyle = "#9a9a9a";
      g.fillRect(18, 92, 92, 3);
      break;
    case "office":
      glass(0, 0, S, 100);
      g.fillStyle = "#ffffff";
      g.fillRect(0, 100, S, 28); // spandrel
      g.fillStyle = "#dfe5ea";
      g.fillRect(0, 0, 4, S); // mullion
      break;
    case "shop":
      glass(8, 34, 112, 94);
      g.fillStyle = "#ffffff";
      g.fillRect(60, 34, 8, 94);
      g.fillStyle = "#2b3640";
      g.fillRect(70, 60, 30, 68); // door
      break;
    case "shed":
      for (let x = 0; x < S; x += 8) {
        g.fillStyle = x % 16 ? "#e6e6e6" : "#ffffff";
        g.fillRect(x, 0, 8, S);
      }
      // A high strip window.
      glass(0, 12, S, 14);
      break;
  }
  const tex = new THREE.CanvasTexture(canvas);
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 8;
  return tex;
}
