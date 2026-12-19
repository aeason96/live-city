// The kit buildings are made from: a frame on the lot, facade parts, walls,
// roofs, doors and the colours they are painted. Shared by every building
// style (buildings.ts, styles.ts). Drawing only; no rules here.
import * as THREE from "three";
import { MeshBuilder, hash01, pick, type V3 } from "./mesh";

export const STOREY_M = 3.2;
export const SHOP_STOREY_M = 4.2;

export const hex = (cs: number[]) => cs.map((c) => new THREE.Color(c));
export const HOUSE_WALL = hex([0xf1e6d2, 0xe9d6b6, 0xf4f0e8, 0xdcc0a0, 0xc98c6c, 0xe3d3bb, 0xd6dccf, 0xe8c9a8]);
export const HOUSE_ROOF = hex([0x8e4b3a, 0x6f4a3c, 0x59606a, 0x9c5d44, 0x4f5358]);
export const FLAT_WALL = hex([0xd8c4a8, 0xc39f83, 0xb2664c, 0xe6dccb, 0xa97b69, 0xcfc8bc, 0xe2cfa5, 0xbfa58c]);
export const SHOP_WALL = hex([0xf3e7d1, 0xece4d6, 0xf4d8b2, 0xe0e6e9]);
export const AWNING = hex([0xb83a2e, 0x227a4a, 0x2a6aa0, 0xd08a1c, 0x7b3f8e, 0x2b8a8a]);
export const OFFICE_WALL = hex([0xd0dce8, 0xbccbdb, 0xdfe3e8, 0xc4d6d6]);
export const SHED_WALL = hex([0xbab4a7, 0xa9adab, 0xc4b79c, 0x9fa9a2, 0xb9a48c]);
export const CIVIC_WALL = new THREE.Color(0xece6d8);
export const COPPER = new THREE.Color(0x5c9a85);
export const FLAT_ROOFS = hex([0x85878a, 0x9a968f, 0x74777a, 0xa6a39b]);
export const ROOF_UNIT = new THREE.Color(0xa3a6a9);
export const GLAZING = new THREE.Color(0x4d6170);
export const SHED_ROOF = new THREE.Color(0x8e9396);
export const CHIMNEY = new THREE.Color(0x8c6a58);
export const PLINTH = new THREE.Color(0xa59c8c);
export const DOOR = hex([0x3b2a20, 0x7a2e2a, 0x23395b, 0x2f4f3a, 0xe8e2d4, 0x5a5f66, 0x8a5a2b]);
export const LAWN = hex([0x7e9f5a, 0x8aa863, 0x73955a]);
export const HEDGE = new THREE.Color(0x4f6e3c);
export const DRIVE = new THREE.Color(0x77736c);
export const PAVING = new THREE.Color(0xc9c2b4);
export const GARAGE_DOOR = new THREE.Color(0xdcdad4);
export const ENTRANCE = new THREE.Color(0x2b3640);
/** The facade textures, one merged mesh each. */
export const FACADES = ["house", "flat", "office", "shop", "shed", "brick", "stone", "ribbon", "deco", "brut", "glass", "plain"] as const;
export type Facade = (typeof FACADES)[number];
export type Parts = Record<Facade, MeshBuilder>;

/** Window bay width (m) for each facade texture. */
export const BAY: Record<Facade, number> = { house: 3.2, flat: 3.6, office: 3, shop: 5, shed: 4, brick: 3, stone: 3.4, ribbon: 6, deco: 2.4, brut: 3.6, glass: 2, plain: 0 };

/**
 * A building's own frame on its lot: u runs along the street from the
 * lot's front corner, v runs back from the street, y is up.
 */
export class Frame {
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

  /** The same directions with the origin moved to (u, v). */
  shifted(u: number, v: number): Frame {
    const [ox, , oz] = this.at(u, v);
    return new Frame(ox, oz, this.ux, this.uz, this.vx, this.vz);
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

  /** A flat ceiling over u0..u1, v0..v1 at height y, facing down: the underside of an overhang. */
  under(b: MeshBuilder, u0: number, v0: number, u1: number, v1: number, y: number, color: THREE.Color) {
    b.face([this.at(u0, v0, y), this.at(u1, v0, y), this.at(u1, v1, y), this.at(u0, v1, y)], color, [0, -1, 0]);
  }

  /** A box with its underside too, for slabs that hang in the air. */
  slab(b: MeshBuilder, u0: number, v0: number, u1: number, v1: number, y0: number, y1: number, color: THREE.Color) {
    this.box(b, u0, v0, u1, v1, y0, y1, color);
    this.under(b, u0, v0, u1, v1, y0, color);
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
 * A pitched roof over u0..u1, v0..v1 from height `top`, with gable ends.
 * Its ridge runs along the street (`alongU`) or back from it. Returns the
 * ridge height.
 */
export function gable(parts: Parts, f: Frame, u0: number, v0: number, u1: number, v1: number, top: number, roof: THREE.Color, wall: THREE.Color, alongU: boolean, pitch = 0.35): number {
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
export function door(parts: Parts, f: Frame, u: number, v: number, width: number, height: number, color: THREE.Color) {
  const h = width / 2;
  f.face(parts.plain, [[u - h, v - 0.06, 0.15], [u + h, v - 0.06, 0.15], [u + h, v - 0.06, height], [u - h, v - 0.06, height]], color, [0, -1, 0]);
  f.box(parts.plain, u - h - 0.25, v - 0.6, u + h + 0.25, v, 0, 0.15, PAVING);
}

/** A flat patch of ground (lawn, drive, path) just above the lot. */
export function patch(parts: Parts, f: Frame, u0: number, v0: number, u1: number, v1: number, y: number, color: THREE.Color) {
  if (u1 - u0 > 0.05 && v1 - v0 > 0.05) f.top(parts.plain, u0, v0, u1, v1, y, color);
}

/** A hipped roof `h` high over the whole of a w by d block. */
export function hipRoof(b: MeshBuilder, f: Frame, w: number, d: number, top: number, h: number, color: THREE.Color) {
  const inset = Math.min(w, d) / 2;
  const ra: [number, number] = [Math.min(inset, w / 2), d / 2];
  const rb: [number, number] = [Math.max(w - inset, w / 2), d / 2];
  f.face(b, [[0, 0, top], [w, 0, top], [rb[0], rb[1], top + h], [ra[0], ra[1], top + h]], color, [0, -1, 1]);
  f.face(b, [[w, d, top], [0, d, top], [ra[0], ra[1], top + h], [rb[0], rb[1], top + h]], color, [0, 1, 1]);
  f.face(b, [[0, d, top], [0, 0, top], [ra[0], ra[1], top + h]], color, [-1, 0, 1]);
  f.face(b, [[w, 0, top], [w, d, top], [rb[0], rb[1], top + h]], color, [1, 0, 1]);
}

/** A flat roof's colour, varied per building. */
export function flatRoof(t: number): THREE.Color {
  return pick(FLAT_ROOFS, hash01(t, 11));
}

/** A few plant boxes on a flat roof. */
export function roofUnits(b: MeshBuilder, f: Frame, w: number, d: number, y: number, t: number) {
  const n = Math.floor(t * 3);
  for (let k = 0; k < n; k++) {
    const s = Math.min(1 + 2 * hash01(t, k, 1), w / 4, d / 4);
    const u = s + 1 + hash01(t, k, 2) * Math.max(0, w - 2 * s - 2);
    const v = s + 1 + hash01(t, k, 3) * Math.max(0, d - 2 * s - 2);
    f.box(b, u - s, v - s, u + s, v + s, y, y + 1.2 + hash01(t, k, 4), ROOF_UNIT);
  }
}


/** A many-sided upright prism (a drum, column or chimney) around (cu, cv). */
export function prism(b: MeshBuilder, f: Frame, cu: number, cv: number, r: number, y0: number, y1: number, color: THREE.Color, sides = 12, cap = true) {
  for (let i = 0; i < sides; i++) {
    const [a0, a1] = [(i / sides) * Math.PI * 2, ((i + 1) / sides) * Math.PI * 2];
    const am = (a0 + a1) / 2;
    const [p, q] = [[cu + r * Math.cos(a0), cv + r * Math.sin(a0)], [cu + r * Math.cos(a1), cv + r * Math.sin(a1)]];
    f.face(b, [[p[0], p[1], y0], [q[0], q[1], y0], [q[0], q[1], y1], [p[0], p[1], y1]], color, [Math.cos(am), Math.sin(am), 0]);
  }
  if (cap) {
    const pts: [number, number, number][] = [];
    for (let i = 0; i < sides; i++) pts.push([cu + r * Math.cos((i / sides) * Math.PI * 2), cv + r * Math.sin((i / sides) * Math.PI * 2), y1]);
    f.face(b, pts, color, [0, 0, 1]);
  }
}

/** A dome of radius r and height h sitting on a circle at height y. */
export function dome(b: MeshBuilder, f: Frame, cu: number, cv: number, r: number, y: number, h: number, color: THREE.Color, sides = 16, rings = 6) {
  const ring = (k: number): [number, number] => {
    const a = (k / rings) * (Math.PI / 2);
    return [r * Math.cos(a), y + h * Math.sin(a)];
  };
  for (let k = 0; k < rings; k++) {
    const [r0, y0] = ring(k);
    const [r1, y1] = ring(k + 1);
    for (let i = 0; i < sides; i++) {
      const [a0, a1] = [(i / sides) * Math.PI * 2, ((i + 1) / sides) * Math.PI * 2];
      const am = (a0 + a1) / 2;
      const c = (rr: number, a: number, yy: number): [number, number, number] => [cu + rr * Math.cos(a), cv + rr * Math.sin(a), yy];
      const pts = r1 < 1e-3 ? [c(r0, a0, y0), c(r0, a1, y0), c(0, 0, y1)] : [c(r0, a0, y0), c(r0, a1, y0), c(r1, a1, y1), c(r1, a0, y1)];
      const tilt = (k + 0.5) / rings;
      f.face(b, pts, color, [Math.cos(am) * (1 - tilt), Math.sin(am) * (1 - tilt), tilt + 0.05]);
    }
  }
}

/** Everything a building style needs to know about one building on its lot. */
export interface Lot {
  parts: Parts;
  f: Frame;
  /** Lot width along the street (m). */
  w: number;
  /** Depth of the building's footprint back from the street (m). */
  d: number;
  lotDepth: number;
  footprint: number;
  floors: number;
  /** A stable number in [0, 1) for this building: picks colours and details. */
  t: number;
  /** Shops take the ground floor of a home or office building. */
  shopsBelow: boolean;
  /** Homes it holds, at 75 m² each. */
  homes: number;
  /** Houses side by side, for a row. */
  row: number;
  /** How well off the neighbourhood is, 0 (poorest) to 1 (richest). */
  wealth: number;
  /** On a lane no van can reach: an alley. */
  lane: boolean;
  /** Car spaces it provides. */
  parking: number;
}

/** Detail picker for a building: a stable number in [0, 1) per `n`. */
export const knob = (t: number) => (n: number) => hash01(t * 1000, n);
