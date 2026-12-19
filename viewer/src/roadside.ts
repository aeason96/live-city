// Roadside shops, after small-town America: single-storey shops on lots
// whose customers drive, set back behind their own car park. A strip of
// shop units under a covered walk, a gas station with its forecourt
// canopy and a little store behind, and a roadside diner. Neighbouring
// strip lots stand wall to wall, so a row of them reads as one strip mall
// with one long car park. Which one a lot gets is a matter of looks only;
// buildings.ts picks it. No rules here.
import * as THREE from "three";
import { BAY, ENTRANCE, PAVING, SHOP_STOREY_M, door, flatRoof, hex, knob, roofUnits, type Frame, type Lot, type Parts } from "./kit";
import { pick } from "./mesh";
import { lit } from "./styles";

/** Least room (m) in front of a building for a row of nose-in spaces and a lane to reach them. */
export const CAR_PARK_MIN_M = 6;

const ASPHALT = new THREE.Color(0x4a4d52);
const LINE = new THREE.Color(0xe9e6dc);
const KERB = new THREE.Color(0xb9b4a8);
const FORECOURT = new THREE.Color(0xa8a59d);
const POST = new THREE.Color(0xd8dade);
const STRIP_WALL = hex([0xe8dcc4, 0xd9c7a3, 0xcfc8bc, 0xb9a48c, 0xe6e1d6, 0x9fa9a2]);
const STRIP_SIGN = hex([0xc8372a, 0x1f4e79, 0x2f5d3e, 0xe0a91c, 0x7b3f8e, 0x2b8a8a, 0xd06a2a]);
const BRAND = hex([0xc8372a, 0x1f6fb8, 0x2a8a4a, 0xe0a91c, 0x1d1f22]);
const PUMP = new THREE.Color(0xeeeeea);
const DINER_SHELL = hex([0xd5d9dc, 0xc9ccd1, 0xe3e5e6]);
const DINER_STRIPE = hex([0xc8372a, 0x1f6fb8, 0x2a8a7a]);
const CAR_PAINT = hex([0xe8e8e8, 0x1d1f22, 0x8a8f96, 0x9b2a24, 0x1f4e79, 0x5a6a4a, 0xc9b28a, 0xd6d6d0]);
const CAR_GLASS = new THREE.Color(0x2a3138);

/** Room in front of the building on a car lot: the lot's depth less the building's. */
export const frontRoom = (L: Lot) => Math.max(0, L.lotDepth - L.d);

/**
 * A car park over the front of the lot, from the street to `v1`: asphalt,
 * a row of nose-in spaces against the building painted out in white, and
 * some of them taken by parked cars (no more than the lot provides).
 */
function carPark(parts: Parts, f: Frame, u0: number, u1: number, v1: number, spaces: number, t: number) {
  const k = knob(t);
  f.top(parts.plain, u0, 0, u1, v1, 0.04, ASPHALT);
  const bay = 2.6;
  const n = Math.max(0, Math.floor((u1 - u0 - 0.6) / bay));
  const start = u0 + (u1 - u0 - n * bay) / 2;
  const sv0 = Math.max(0.5, v1 - 5);
  for (let i = 0; i <= n; i++) {
    const u = start + i * bay;
    f.top(parts.plain, u - 0.06, sv0, u + 0.06, v1 - 0.3, 0.06, LINE);
  }
  // Cars: as many as the lot's spaces at most, in the spaces they pick.
  let cars = Math.min(n, Math.round(spaces * (0.4 + 0.5 * k(40))));
  for (let i = 0; i < n && cars > 0; i++) {
    if (k(41 + i) < 0.35 && n - i > cars) continue;
    cars--;
    parkedCar(parts, f, start + (i + 0.5) * bay, v1 - 0.6 - 2.3, pick(CAR_PAINT, k(60 + i)));
  }
}

/** A parked car nosed in toward the building, centred on (u, v), 4.5 m long. */
function parkedCar(parts: Parts, f: Frame, u: number, v: number, paint: THREE.Color) {
  f.box(parts.plain, u - 0.88, v - 2.25, u + 0.88, v + 2.25, 0.3, 1.0, paint);
  f.box(parts.plain, u - 0.8, v - 1.1, u + 0.8, v + 1.0, 1.0, 1.45, CAR_GLASS);
  f.top(parts.plain, u - 0.7, v - 1.0, u + 0.7, v + 0.9, 1.47, paint);
}

/** A tall sign by the street: a post with a lit panel on top. */
function pylon(parts: Parts, f: Frame, u: number, h: number, panelW: number, color: THREE.Color) {
  f.box(parts.plain, u - 0.15, 0.4, u + 0.15, 0.7, 0, h, POST);
  lit(parts.plain, color, 1.3, () => f.box(parts.plain, u - panelW / 2, 0.35, u + panelW / 2, 0.75, h, h + 1.6, color));
}

/**
 * Strip shops: a row of shop units across the lot, each with a glass
 * front and its own lit sign, under a flat roof that runs out over a
 * covered walk on slim posts, behind a car park.
 */
export function stripShops(L: Lot) {
  const { parts, f, w, d, t } = L;
  const k = knob(t);
  const s = frontRoom(L);
  const g = f.shifted(0, s);
  const wall = pick(STRIP_WALL, k(1));
  const h = SHOP_STOREY_M;
  const walk = 2.4;
  carPark(parts, f, 0, w, s - walk, L.parking, t);
  f.top(parts.plain, 0, s - walk, w, s, 0.12, PAVING);
  f.box(parts.plain, 0, s - walk - 0.2, w, s - walk, 0, 0.14, KERB);
  g.walls(parts.flat, 0, 0, w, d, 0, h, wall, BAY.flat, h, parts.shop, wall);
  // A parapet a little higher than the roof, and the roof run out over the walk.
  const top = h + 0.9;
  g.walls(parts.plain, 0, 0, w, d, h, top, wall);
  g.top(parts.plain, 0, 0, w, d, h + 0.3, flatRoof(t));
  g.slab(parts.plain, 0, -walk, w, 0, h - 0.4, h - 0.1, wall.clone().multiplyScalar(0.9));
  for (let u = 0.4; u < w; u += Math.max(3, w / Math.max(1, Math.round(w / 6)))) g.box(parts.plain, u - 0.1, -walk + 0.2, u + 0.1, -walk + 0.4, 0, h - 0.4, POST);
  // One sign per unit, along the fascia over the walk.
  const units = Math.max(1, Math.round(w / 7));
  const uw = w / units;
  for (let i = 0; i < units; i++) {
    const sign = pick(STRIP_SIGN, k(10 + i));
    const [a, b] = [i * uw + uw * 0.18, (i + 1) * uw - uw * 0.18];
    lit(parts.plain, sign, 1.2, () => g.box(parts.plain, a, -walk - 0.12, b, -walk, h - 0.3, h + 0.5, sign));
  }
  roofUnits(parts.plain, g, w, d, h + 0.3, k(3));
  if (k(4) < 0.4) pylon(parts, f, w - 1, 5.5, Math.min(3, w * 0.25), pick(STRIP_SIGN, k(5)));
}

/**
 * A gas station: pump islands under a flat canopy with a lit band round
 * its edge, a small store at the back of the lot and a price sign by the
 * street.
 */
export function gasStation(L: Lot) {
  const { parts, f, w, d, t } = L;
  const k = knob(t);
  const brand = pick(BRAND, k(1));
  // The store is shallower than the building's footprint; the canopy has the rest.
  const sd = Math.max(6, Math.min(d, 9));
  const sv = L.lotDepth - sd;
  f.top(parts.plain, 0, 0, w, sv, 0.04, ASPHALT);
  // The forecourt under the canopy, in concrete.
  const [cu0, cu1] = [Math.min(2, w * 0.1), w - Math.min(2, w * 0.1)];
  const [cv0, cv1] = [1.5, Math.max(6, sv - 3)];
  f.top(parts.plain, cu0 - 1, cv0 - 0.5, cu1 + 1, cv1 + 0.5, 0.06, FORECOURT);
  // Pump islands run back from the street, so cars pull in from it.
  const islands = Math.max(1, Math.min(3, Math.floor((cu1 - cu0) / 6)));
  const gap = (cu1 - cu0) / islands;
  const len = Math.min(6, cv1 - cv0 - 2);
  const mid = (cv0 + cv1) / 2;
  for (let i = 0; i < islands; i++) {
    const u = cu0 + gap * (i + 0.5);
    f.box(parts.plain, u - 0.6, mid - len / 2, u + 0.6, mid + len / 2, 0, 0.2, KERB);
    for (const v of [mid - len / 4, mid + len / 4]) {
      f.box(parts.plain, u - 0.35, v - 0.45, u + 0.35, v + 0.45, 0.2, 1.8, PUMP);
      f.box(parts.plain, u - 0.37, v - 0.47, u + 0.37, v + 0.47, 1.55, 1.8, brand);
    }
    f.box(parts.plain, u - 0.2, mid - 0.2, u + 0.2, mid + 0.2, 0.2, 5, POST);
  }
  // The canopy: white underneath, a band in the brand's colour that glows after dark.
  const ch = 5;
  f.slab(parts.plain, cu0, cv0, cu1, cv1, ch, ch + 0.3, POST);
  lit(parts.plain, brand, 1.1, () => f.walls(parts.plain, cu0, cv0, cu1, cv1, ch + 0.3, ch + 1.1, brand));
  f.top(parts.plain, cu0, cv0, cu1, cv1, ch + 1.0, POST);
  lit(parts.plain, new THREE.Color(0.9, 0.9, 0.85), 1.6, () => f.under(parts.plain, cu0 + 0.5, cv0 + 0.5, cu1 - 0.5, cv1 - 0.5, ch - 0.02, new THREE.Color(0.9, 0.9, 0.85)));
  // The store: glass front, a sign band in the brand's colour, flat roof.
  const g = f.shifted(0, sv);
  const sw = Math.min(w, Math.max(8, w * 0.7));
  const su = (w - sw) / 2;
  const wall = pick(STRIP_WALL, k(2));
  const h = SHOP_STOREY_M - 0.6;
  g.walls(parts.flat, su, 0, su + sw, sd, 0, h, wall, BAY.flat, h, parts.shop, wall);
  g.top(parts.plain, su, 0, su + sw, sd, h, flatRoof(t));
  lit(parts.plain, brand, 1.1, () => g.box(parts.plain, su, -0.15, su + sw, 0, h - 0.7, h + 0.3, brand));
  // A price sign at the street corner, and air and water by the store.
  pylon(parts, f, 0.9, 6.5, 2, brand);
  f.box(parts.plain, su + sw + 0.5, sv - 1.2, su + sw + 1.0, sv - 0.6, 0, 1.3, brand);
}

/**
 * A roadside diner: a long, low dining car in stainless steel with a
 * coloured band under its windows and a curved roof, the kitchen behind,
 * a car park in front and a tall sign by the road.
 */
export function diner(L: Lot) {
  const { parts, f, w, d, t } = L;
  const k = knob(t);
  const s = frontRoom(L);
  carPark(parts, f, 0, w, s - 1.5, L.parking, t);
  f.top(parts.plain, 0, s - 1.5, w, s, 0.12, PAVING);
  const g = f.shifted(0, s);
  const shell = pick(DINER_SHELL, k(1));
  const stripe = pick(DINER_STRIPE, k(2));
  const len = Math.min(w - 1, 18);
  const [u0, u1] = [(w - len) / 2, (w + len) / 2];
  const dd = Math.min(d, 6.5);
  const eave = 3.2;
  g.walls(parts.ribbon, u0, 0, u1, dd, 0.6, eave, shell, BAY.ribbon, eave - 0.6);
  g.box(parts.plain, u0 - 0.05, -0.05, u1 + 0.05, dd + 0.05, 0, 0.6, KERB);
  g.box(parts.plain, u0 - 0.06, -0.06, u1 + 0.06, dd + 0.06, 0.6, 1.0, stripe);
  // A barrel roof along the car.
  const n = 8;
  const rise = 0.9;
  const arc = (i: number): [number, number] => {
    const a = Math.PI * (i / n);
    return [dd / 2 - (dd / 2) * Math.cos(a), eave + rise * Math.sin(a)];
  };
  for (let i = 0; i < n; i++) {
    const [v0, y0] = arc(i);
    const [v1, y1] = arc(i + 1);
    g.face(parts.plain, [[u0, v0, y0], [u1, v0, y0], [u1, v1, y1], [u0, v1, y1]], shell.clone().multiplyScalar(0.95), [0, -(y1 - y0), v1 - v0]);
    g.face(parts.plain, [[u0, dd / 2, eave], [u0, v1, y1], [u0, v0, y0]], shell, [-1, 0, 0]);
    g.face(parts.plain, [[u1, dd / 2, eave], [u1, v0, y0], [u1, v1, y1]], shell, [1, 0, 0]);
  }
  // The door in a little vestibule, and the kitchen behind.
  const du = u0 + len * (0.3 + 0.4 * k(3));
  g.box(parts.plain, du - 1.2, -1.2, du + 1.2, 0, 0, 2.8, shell);
  door(parts, g.shifted(0, -1.2), du, 0, 1.4, 2.3, ENTRANCE);
  if (d > dd + 1) g.box(parts.plain, u0 + 1, dd, u1 - 1, d, 0, 3.4, pick(STRIP_WALL, k(4)));
  pylon(parts, f, w - 1, 7, Math.min(3.5, w * 0.3), stripe);
}
