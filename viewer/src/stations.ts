// Transit models: stations where lines start (bus station, tram station,
// subway station), the stops along lines, and tram track in the street.
// Each is built in a local frame: x runs along the street the way the line
// leaves, z runs out from the kerb on the right-hand side (0 at the kerb),
// y is up from the road. The scene and the model gallery place them. Drawing
// only; no rules here.
import * as THREE from "three";
import { MeshBuilder } from "./mesh";

const PAVING = new THREE.Color(0xc4beb2);
const KERB = new THREE.Color(0xe2ded5);
const CONCRETE = new THREE.Color(0xb3aea4);
const STEEL = new THREE.Color(0x4a4f55);
const GLASS = new THREE.Color(0x8fb3c4);
const DARK_GLASS = new THREE.Color(0x3e5563);
const CREAM = new THREE.Color(0xeee6d6);
const BRICK = new THREE.Color(0xa9583f);
const ROOF = new THREE.Color(0x6d7175);
const WOOD = new THREE.Color(0x9a6b45);
const STAIR = new THREE.Color(0x2b2f33);
const RAIL = new THREE.Color(0x7b8086);
const TRACK_BED = new THREE.Color(0x4b4e52);
const ASPHALT = new THREE.Color(0x55595e);
const MARKING = new THREE.Color(0xe8e6df);

/** The transit kinds the viewer draws stations for. */
export type TransitKind = "bus" | "tram" | "metro";

/** A slab with its underside too, so it reads from below. */
function slab(b: MeshBuilder, x0: number, z0: number, x1: number, z1: number, y0: number, y1: number, color: THREE.Color) {
  b.box(x0, z0, x1, z1, y0, y1, color);
  b.face([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], color, [0, -1, 0]);
}

/** A post from the ground to `top`. */
function post(b: MeshBuilder, x: number, z: number, top: number, color = STEEL, w = 0.18) {
  b.box(x - w / 2, z - w / 2, x + w / 2, z + w / 2, 0, top, color);
}

/** A bench along x, seat at 0.45 m. */
function bench(b: MeshBuilder, x0: number, x1: number, z: number) {
  slab(b, x0, z - 0.22, x1, z + 0.22, 0.42, 0.48, WOOD);
  b.box(x0, z + 0.18, x1, z + 0.24, 0.48, 0.9, WOOD);
  for (const x of [x0 + 0.2, x1 - 0.2]) b.box(x - 0.04, z - 0.2, x + 0.04, z + 0.2, 0, 0.42, STEEL);
}

/** A sign on a pole: the line's colour on a panel at the top. */
function pylon(b: MeshBuilder, x: number, z: number, top: number, accent: THREE.Color, panel = 1.1) {
  post(b, x, z, top - panel * 0.4, STEEL, 0.14);
  slab(b, x - 0.08, z - panel / 2, x + 0.08, z + panel / 2, top - panel, top, accent);
}

/**
 * A glass shelter `length` m long with its back to the buildings, from
 * x0, `depth` m deep from z0: roof, glass back and ends, a bench, and the
 * line's colour on the roof edge.
 */
function shelter(b: MeshBuilder, x0: number, length: number, z0: number, depth: number, accent: THREE.Color, y = 0) {
  const [x1, z1] = [x0 + length, z0 + depth];
  slab(b, x0 - 0.3, z0 - 0.4, x1 + 0.3, z1 + 0.1, y + 2.45, y + 2.6, ROOF);
  b.box(x0 - 0.3, z0 - 0.42, x1 + 0.3, z0 - 0.38, y + 2.3, y + 2.6, accent);
  b.box(x0, z1 - 0.06, x1, z1, y + 0.15, y + 2.45, GLASS);
  for (const x of [x0, x1 - 0.06]) b.box(x, z0 + 0.6, x + 0.06, z1, y + 0.15, y + 2.45, GLASS);
  for (const x of [x0, x1]) for (const z of [z0 + 0.1, z1 - 0.1]) post(b, x, z, y + 2.45, STEEL, 0.1);
  bench(b, x0 + 0.5, x1 - 0.5, z1 - 0.45);
}

/**
 * Bus station (T1): a terminus with three bus bays along the kerb under a
 * long canopy, a waiting hall with a glass front behind, and a sign pylon.
 * Buses lay over in the bays behind the first stop (x < 0).
 */
export function busStation(accent: THREE.Color, kerb = 4): THREE.BufferGeometry {
  const b = new MeshBuilder();
  // The bay lane, where buses wait behind the first stop: road surface
  // beyond the street's end too.
  b.top(-40, -kerb, 0, 0, 0.2, ASPHALT);
  for (const x of [-27, -14]) b.top(x - 0.1, -kerb + 0.6, x + 0.1, -0.2, 0.21, MARKING);
  // Paved forecourt and platform edge.
  b.top(-40, 0, 6, 18, 0.14, PAVING);
  b.box(-40, 0, 6, 0.35, 0.0, 0.2, KERB);
  // Canopy over the bays and platform, on a row of columns.
  slab(b, -40, 0.5, 4, 8.5, 4.2, 4.5, CREAM);
  b.box(-40, 0.45, 4, 0.55, 3.9, 4.5, accent);
  for (let x = -36; x <= 2; x += 9.5) post(b, x, 6.5, 4.2, STEEL, 0.3);
  for (const x of [-34, -21, -8]) bench(b, x, x + 3, 6.0);
  // Waiting hall: glass front to the platform, solid back.
  b.box(-34, 9, -6, 17, 0.14, 4.6, CREAM);
  b.box(-33, 8.95, -7, 9.0, 0.5, 4.0, DARK_GLASS);
  slab(b, -35, 8.5, -5, 17.5, 4.6, 5.0, ROOF);
  // Name band in the line colour along the hall.
  b.box(-33, 8.4, -7, 8.5, 4.6, 5.0, accent);
  // Departure board and pylon.
  b.box(-2, 6.6, 1, 6.8, 1.0, 2.6, STAIR);
  pylon(b, 4.8, 1.5, 6.5, accent, 1.6);
  return b.geometry();
}

/**
 * Tram station (T2): a raised platform 40 m long along the kerb, level with
 * the tram floor, under a slim canopy with glass wind screens, a ticket
 * machine, and a small brick waiting room at its far end.
 */
export function tramStation(accent: THREE.Color, kerb = 4): THREE.BufferGeometry {
  const b = new MeshBuilder();
  // Siding where trams wait behind the first stop.
  const lane = -(kerb - TRAM_LANE_M);
  b.top(-46, -kerb, 0, 0, 0.2, ASPHALT);
  b.top(-46, lane - (GAUGE_M + 0.9) / 2, 0, lane + (GAUGE_M + 0.9) / 2, 0.205, TRACK_BED);
  for (const r of [-GAUGE_M / 2, GAUGE_M / 2]) b.top(-46, lane + r - 0.045, 0, lane + r + 0.045, 0.212, RAIL);
  b.box(-47, lane - 1.2, -46, lane + 1.2, 0.2, 1.0, accent);
  b.box(-36, 0, 4, 3.2, 0.0, 0.32, CONCRETE);
  b.box(-36, 0, 4, 0.3, 0.32, 0.34, KERB);
  // Canopy on a spine of columns.
  slab(b, -30, 0.4, -2, 3.4, 3.4, 3.6, GLASS);
  b.box(-30, 0.35, -2, 0.45, 3.3, 3.6, accent);
  for (let x = -28; x <= -4; x += 6) post(b, x, 2.6, 3.4, STEEL, 0.2);
  for (let x = -27; x <= -6; x += 6) b.box(x, 3.0, x + 4, 3.06, 0.32, 2.4, GLASS);
  bench(b, -24, -20, 2.5);
  bench(b, -14, -10, 2.5);
  b.box(-1.2, 2.4, -0.4, 2.9, 0.32, 1.9, accent);
  // Waiting room at the back end, under a pitched roof.
  b.top(-46, 0, -36, 9, 0.14, PAVING);
  b.box(-45, 3.5, -37, 9, 0.14, 3.6, BRICK);
  b.box(-44, 3.45, -38, 3.5, 0.6, 2.8, DARK_GLASS);
  const [x0, x1, z0, z1, y0, y1] = [-45.6, -36.4, 2.9, 9.6, 3.6, 5.6];
  const zm = (z0 + z1) / 2;
  b.face([[x0, y0, z0], [x1, y0, z0], [x1, y1, zm], [x0, y1, zm]], ROOF, [0, 1, -1]);
  b.face([[x1, y0, z1], [x0, y0, z1], [x0, y1, zm], [x1, y1, zm]], ROOF, [0, 1, 1]);
  b.face([[x0, y0, z1], [x0, y0, z0], [x0, y1, zm]], BRICK, [-1, 0, 0]);
  b.face([[x1, y0, z0], [x1, y0, z1], [x1, y1, zm]], BRICK, [1, 0, 0]);
  pylon(b, 3.4, 2.2, 4.2, accent);
  return b.geometry();
}

/**
 * Subway entrance (part of T3 and the metro stop): stairs going down
 * between railings under a glass canopy, beside a sign pylon. `x0` is where
 * the stairs start, running toward +x.
 */
function subwayEntrance(b: MeshBuilder, x0: number, z0: number, accent: THREE.Color) {
  const [len, w] = [7, 3];
  b.top(x0 - 2, z0 - 1.5, x0 + len + 1.5, z0 + w + 1.5, 0.14, PAVING);
  // Steps falling into a dark well.
  for (let i = 0; i < 8; i++) {
    const x = x0 + (i * len) / 8;
    b.top(x, z0, x + len / 8, z0 + w, 0.13 - i * 0.02, i < 6 ? CONCRETE : STAIR);
  }
  b.top(x0 + len * 0.75, z0, x0 + len, z0 + w, 0.135, STAIR);
  // Railings on three sides.
  for (const z of [z0 - 0.1, z0 + w]) b.box(x0, z, x0 + len, z + 0.1, 0.14, 1.1, STEEL);
  b.box(x0 - 0.1, z0 - 0.1, x0, z0 + w + 0.1, 0.14, 1.1, STEEL);
  // Glass canopy on four posts.
  slab(b, x0 - 0.5, z0 - 0.6, x0 + len + 0.5, z0 + w + 0.6, 2.9, 3.05, GLASS);
  b.box(x0 - 0.5, z0 - 0.62, x0 + len + 0.5, z0 - 0.58, 2.75, 3.05, accent);
  for (const x of [x0 - 0.2, x0 + len + 0.2]) for (const z of [z0 - 0.3, z0 + w + 0.3]) post(b, x, z, 2.9, STEEL, 0.12);
  // The metro sign: a cube in the line colour on a tall post.
  post(b, x0 + len + 1, z0 - 1, 4.4, STEEL, 0.16);
  slab(b, x0 + len + 0.55, z0 - 1.45, x0 + len + 1.45, z0 - 0.55, 4.2, 5.1, accent);
}

/**
 * Subway station (T3): a glass ticket hall on a small plaza, its roof in
 * the line's colour, with a stair entrance in front and a ventilation
 * kiosk.
 */
export function subwayStation(accent: THREE.Color): THREE.BufferGeometry {
  const b = new MeshBuilder();
  b.top(-16, 0, 16, 22, 0.14, PAVING);
  subwayEntrance(b, -6, 2.5, accent);
  // Ticket hall.
  b.box(-14, 9, 6, 20, 0.14, 4.8, GLASS);
  b.box(-14, 9, -10, 20, 0.14, 4.8, CREAM);
  b.box(2, 9, 6, 20, 0.14, 4.8, CREAM);
  slab(b, -15, 8, 7, 21, 4.8, 5.4, accent);
  b.box(-6, 8.95, -2, 9.0, 0.14, 3.0, STAIR);
  // Ventilation kiosk with louvres.
  b.box(10, 12, 14, 16, 0.14, 2.6, CONCRETE);
  for (let y = 0.8; y < 2.4; y += 0.4) b.box(9.95, 12.5, 10, 15.5, y, y + 0.15, STEEL);
  return b.geometry();
}

/** A bus stop (T4): a pole with the line's sign and a glass shelter on the sidewalk. */
export function busStop(accent: THREE.Color): THREE.BufferGeometry {
  const b = new MeshBuilder();
  pylon(b, 2, 0.6, 2.9, accent, 0.7);
  shelter(b, -4.5, 4, 1.0, 1.4, accent, 0.14);
  return b.geometry();
}

/** A tram stop (T5): a raised platform for one tram with a shelter. */
export function tramStop(accent: THREE.Color): THREE.BufferGeometry {
  const b = new MeshBuilder();
  b.box(-30, 0, 2, 2.6, 0.0, 0.32, CONCRETE);
  b.box(-30, 0, 2, 0.3, 0.32, 0.34, KERB);
  shelter(b, -18, 6, 0.7, 1.6, accent, 0.32);
  pylon(b, 1.2, 1.8, 3.4, accent, 0.7);
  return b.geometry();
}

/** A metro stop (T6): a subway entrance on the sidewalk. */
export function metroStop(accent: THREE.Color): THREE.BufferGeometry {
  const b = new MeshBuilder();
  subwayEntrance(b, -3.5, 1.5, accent);
  return b.geometry();
}

/** The station model for a kind. */
export function stationGeometry(kind: TransitKind, accent: THREE.Color, kerb = 4): THREE.BufferGeometry {
  return kind === "bus" ? busStation(accent, kerb) : kind === "tram" ? tramStation(accent, kerb) : subwayStation(accent);
}

/** The stop model for a kind. */
export function stopGeometry(kind: TransitKind, accent: THREE.Color): THREE.BufferGeometry {
  return kind === "bus" ? busStop(accent) : kind === "tram" ? tramStop(accent) : metroStop(accent);
}

/** How far each direction's tram runs right of the street's centre line, m (as vehicles are drawn). */
export const TRAM_LANE_M = 3;
/** Standard gauge, m. */
const GAUGE_M = 1.435;

/**
 * Tram track (T7) along a polyline of scene points at road height `y`:
 * for each direction a dark track bed with two steel rails set in it,
 * `TRAM_LANE_M` right of the centre line. Points are [x, z].
 */
export function tramTrack(points: [number, number][], y: number): THREE.BufferGeometry {
  const b = new MeshBuilder();
  for (let i = 0; i + 1 < points.length; i++) {
    const [ax, az] = points[i];
    const [bx, bz] = points[i + 1];
    const len = Math.hypot(bx - ax, bz - az) || 1;
    // Right of the way out, and the way back runs on the other side.
    const [nx, nz] = [-(bz - az) / len, (bx - ax) / len];
    for (const side of [1, -1]) {
      const off = side * TRAM_LANE_M;
      const at = (d: number): [number, number, number, number] => [ax + nx * (off + d), az + nz * (off + d), bx + nx * (off + d), bz + nz * (off + d)];
      const [x0, z0, x1, z1] = at(0);
      b.strip(x0, z0, x1, z1, GAUGE_M + 0.9, y + 0.005, TRACK_BED, 0.6);
      for (const r of [-GAUGE_M / 2, GAUGE_M / 2]) {
        const [p0, q0, p1, q1] = at(r);
        b.strip(p0, q0, p1, q1, 0.09, y + 0.012, RAIL, 0.6);
      }
    }
  }
  return b.geometry();
}
