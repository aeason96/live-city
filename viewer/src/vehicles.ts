// Cars, buses and trains, and people walking and cycling, as instanced
// meshes placed from the simulation's mover records. Everything is built
// life size, in metres, to the same scale as buildings and streets. Close
// up it is drawn life size; only once the camera is far enough away that
// a person would shrink below a few pixels are movers drawn larger (see
// `viewScale`), so they stay visible from a city-wide view. No rules here.
import * as THREE from "three";
import { MeshBuilder, hash01, pick } from "./mesh";
import { fadeWithNight, glowAtNight } from "./night";
import { CARRIAGEWAY_M, SIDEWALK_M, SURFACE_Y } from "./roads";
/** Floats per car record: x, y, dir x, dir y, id. */
export const CAR_STRIDE = 5;
/** Floats per transit record: x, y, dir x, dir y, kind. */
export const TRANSIT_STRIDE = 5;

/**
 * Floats per person record: x, y, dir x, dir y, mode (0 walk, 1 bike), id,
 * and the kind of street they are on (as in roads.ts).
 */
export const PERSON_STRIDE = 7;

/**
 * How much larger than life movers are drawn when the camera is
 * `distance` metres from what it looks at. Life size up to `lifeWithinM`,
 * then growing with distance (so they keep about the same size on screen)
 * up to `max` times.
 */
export function viewScale(distance: number, lifeWithinM: number, max: number): number {
  return Math.min(max, Math.max(1, distance / lifeWithinM));
}
/** People are life size within this camera distance, metres. */
export const PERSON_LIFE_WITHIN_M = 300;
/** At most this many times life size, from far away. */
export const PERSON_MAX_SCALE = 3;
/** Vehicles are life size within this camera distance, metres. */
export const VEHICLE_LIFE_WITHIN_M = 600;
/** At most this many times life size, from far away. */
export const VEHICLE_MAX_SCALE = 1.5;

/**
 * Where walkers go, metres right of the centre line of a street of `kind`:
 * the middle of the sidewalk (`lane` picks a line across it), clear of the kerb and of shop awnings. On a
 * car-free street (paved wall to wall) they keep to the right side.
 */
export function walkOffsetM(kind: number, lane = 0.5): number {
  const half = (CARRIAGEWAY_M[kind] ?? CARRIAGEWAY_M[1]) / 2;
  const side = SIDEWALK_M[kind] ?? SIDEWALK_M[1];
  // `lane` (0..1) spreads people across the middle 40% of the sidewalk.
  return side > 0 ? half + side * (0.3 + 0.4 * lane) : half * (0.4 + 0.4 * lane);
}

/** Height walkers stand at: the sidewalk top, or the paving of a car-free street. */
export function walkSurfaceY(kind: number): number {
  return (SIDEWALK_M[kind] ?? SIDEWALK_M[1]) > 0 ? SURFACE_Y.side : SURFACE_Y.road;
}

/** Where cyclists go: in the road, just inside the kerb. */
export function bikeOffsetM(kind: number): number {
  const half = (CARRIAGEWAY_M[kind] ?? CARRIAGEWAY_M[1]) / 2;
  return SIDEWALK_M[kind] ? half - 0.8 : half * 0.25;
}

/** Everyday clothing: tops in muted and bright colours. */
export const CLOTHES = [
  0x2d3e50, 0x34495e, 0x7f8c8d, 0xc0392b, 0x27ae60, 0x2980b9, 0xf1c40f, 0x8e44ad, 0xe67e22, 0xecf0f1, 0x5b4636,
].map((c) => new THREE.Color(c));

/** Common car paint colours, roughly in proportion to how often they are seen. */
export const PAINT = [
  0xf2f2f0, 0xf2f2f0, 0xf2f2f0, 0x1d1f22, 0x1d1f22, 0x1d1f22, 0x9a9ea3, 0x9a9ea3, 0x5d6268, 0x5d6268,
  0xa3262a, 0x274b8a, 0x2f5d3e, 0xc8b48c, 0x7a1f2e, 0xd9a02b,
].map((c) => new THREE.Color(c));

/**
 * Livery per transit kind (bus, tram, metro, rail), and length, width and
 * height in metres before scaling.
 */
export const TRANSIT: { color: number; size: [number, number, number] }[] = [
  { color: 0x2e86c1, size: [12, 2.55, 3.1] },
  { color: 0xc0392b, size: [32, 2.65, 3.5] },
  { color: 0x8e44ad, size: [60, 2.9, 3.6] },
  { color: 0x34495e, size: [80, 3, 4] },
];

/**
 * A car: body, glasshouse and dark wheels, 4.5 m long and facing +x. The
 * body is white so each car's paint colour shows; glass and wheels are
 * dark whatever the paint.
 */
export function carGeometry(): THREE.BufferGeometry {
  const b = new MeshBuilder();
  const white = new THREE.Color(1, 1, 1);
  const glass = new THREE.Color(0.16, 0.19, 0.22);
  const tyre = new THREE.Color(0.08, 0.08, 0.08);
  b.box(-2.25, -0.88, 2.25, 0.88, 0.3, 1.0, white); // body
  b.box(-1.25, -0.8, 0.85, 0.8, 1.0, 1.45, glass); // cabin
  b.top(-1.15, -0.7, 0.75, 0.7, 1.47, white); // roof
  for (const x of [-1.45, 1.45]) {
    for (const z of [-0.9, 0.9]) b.box(x - 0.33, z - 0.12, x + 0.33, z + 0.12, 0, 0.62, tyre);
  }
  // Headlights and tail lights, lit after dark.
  const lamp = new THREE.Color(0.95, 0.95, 0.88);
  const tail = new THREE.Color(0.55, 0.05, 0.04);
  for (const z of [-0.62, 0.62]) {
    b.glow = [2.2, 2.1, 1.8];
    b.box(2.25, z - 0.22, 2.3, z + 0.22, 0.62, 0.82, lamp);
    b.glow = [1.6, 0.06, 0.04];
    b.box(-2.3, z - 0.24, -2.25, z + 0.24, 0.66, 0.84, tail);
  }
  b.glow = null;
  return b.geometry();
}

/**
 * Light thrown on the road ahead of a car by its headlights: a flat
 * fan, bright at the car and fading out 16 m ahead. Drawn added on top
 * of the road, as bright as it is dark.
 */
export function beamGeometry(): THREE.BufferGeometry {
  const pos = [2.4, 0.05, -0.9, 2.4, 0.05, 0.9, 18, 0.05, 3.4, 18, 0.05, -3.4];
  const col = [1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0];
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  geo.setAttribute("color", new THREE.Float32BufferAttribute(col, 3));
  geo.setIndex([0, 2, 1, 0, 3, 2]);
  return geo;
}

/**
 * A transit vehicle 1 m long (scaled per kind): body in the livery colour,
 * a dark window band, and a light roof.
 */
export function transitGeometry(): THREE.BufferGeometry {
  const b = new MeshBuilder();
  const white = new THREE.Color(1, 1, 1);
  const band = new THREE.Color(0.18, 0.22, 0.26);
  const roof = new THREE.Color(0.85, 0.86, 0.87);
  b.walls(-0.5, -0.5, 0.5, 0.5, 0.12, 0.45, white);
  // Windows lit from inside after dark.
  b.glow = [0.9, 0.75, 0.5];
  b.walls(-0.5, -0.5, 0.5, 0.5, 0.45, 0.85, band);
  b.glow = null;
  b.walls(-0.5, -0.5, 0.5, 0.5, 0.85, 1, white);
  b.top(-0.5, -0.5, 0.5, 0.5, 1, roof);
  return b.geometry();
}

/**
 * A person 1.75 m tall facing +x: dark legs, a white top (tinted per
 * person) and a head. With `bike`, seated on a bicycle.
 */
export function personGeometry(bike: boolean): THREE.BufferGeometry {
  const b = new MeshBuilder();
  const white = new THREE.Color(1, 1, 1);
  const legs = new THREE.Color(0.2, 0.22, 0.28);
  const skin = new THREE.Color(0.85, 0.68, 0.55);
  const metal = new THREE.Color(0.12, 0.12, 0.12);
  if (bike) {
    for (const x of [-0.55, 0.55]) b.box(x - 0.33, -0.03, x + 0.33, 0.03, 0, 0.66, metal); // wheels
    b.box(-0.55, -0.04, 0.55, 0.04, 0.55, 0.65, metal); // frame
    b.box(-0.3, -0.12, 0.05, 0.12, 0.6, 0.95, legs);
    b.box(-0.25, -0.2, 0.15, 0.2, 0.95, 1.5, white);
    b.box(-0.1, -0.11, 0.12, 0.11, 1.5, 1.75, skin);
  } else {
    b.box(-0.12, -0.18, 0.12, 0.18, 0, 0.85, legs);
    b.box(-0.14, -0.23, 0.14, 0.23, 0.85, 1.5, white);
    b.box(-0.11, -0.11, 0.11, 0.11, 1.5, 1.75, skin);
  }
  return b.geometry();
}

/**
 * Scale and livery of a transit vehicle of `kind` (0 bus, 1 tram, 2 metro,
 * 3 rail): the unit `transitGeometry` stretched to the vehicle's size.
 */
export function transitStyle(kind: number, scale: THREE.Vector3, color: THREE.Color) {
  const t = TRANSIT[kind] ?? TRANSIT[0];
  scale.set(t.size[0], t.size[2], t.size[1]);
  color.set(t.color);
}

/** Instanced cars, one colour per car that stays the same all day. */
export class Fleet {
  readonly cars: THREE.InstancedMesh;
  /** Headlight beams on the road, one per car, placed with the cars. */
  readonly beams: THREE.InstancedMesh;
  readonly transit: THREE.InstancedMesh;
  readonly walkers: THREE.InstancedMesh;
  readonly cyclists: THREE.InstancedMesh;
  /** Current larger-than-life factors (see `viewScale`). */
  private personScale = 1;
  private vehicleScale = 1;
  private last?: () => void;
  private lastPeople?: () => void;

  constructor(carCapacity: number, transitCapacity: number, peopleCapacity = 20000) {
    const mat = new THREE.MeshLambertMaterial({ vertexColors: true });
    glowAtNight(mat);
    this.cars = new THREE.InstancedMesh(carGeometry(), mat, carCapacity);
    const beamMat = new THREE.MeshBasicMaterial({
      vertexColors: true,
      color: new THREE.Color(0xfff0d0).multiplyScalar(0.35),
      transparent: true,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
      side: THREE.DoubleSide,
      polygonOffset: true,
      polygonOffsetFactor: -4,
      polygonOffsetUnits: -8,
    });
    fadeWithNight(beamMat);
    this.beams = new THREE.InstancedMesh(beamGeometry(), beamMat, carCapacity);
    // The same placements as the cars: no extra work per frame.
    this.beams.instanceMatrix = this.cars.instanceMatrix;
    this.beams.count = 0;
    this.beams.frustumCulled = false;
    this.transit = new THREE.InstancedMesh(transitGeometry(), mat, transitCapacity);
    this.walkers = new THREE.InstancedMesh(personGeometry(false), mat, peopleCapacity);
    this.cyclists = new THREE.InstancedMesh(personGeometry(true), mat, peopleCapacity);
    for (const m of [this.cars, this.transit, this.walkers, this.cyclists]) {
      m.count = 0;
      m.frustumCulled = false;
      m.castShadow = true;
      m.setColorAt(0, new THREE.Color());
    }
  }

  /**
   * Sets how far the camera is from what it looks at, metres, and redraws
   * the last movers if that changes how large they are drawn.
   */
  setViewDistance(distance: number) {
    const p = viewScale(distance, PERSON_LIFE_WITHIN_M, PERSON_MAX_SCALE);
    const v = viewScale(distance, VEHICLE_LIFE_WITHIN_M, VEHICLE_MAX_SCALE);
    if (Math.abs(p - this.personScale) < 0.02 && Math.abs(v - this.vehicleScale) < 0.02) return;
    this.personScale = p;
    this.vehicleScale = v;
    this.last?.();
    this.lastPeople?.();
  }

  /**
   * Places cars and transit vehicles. Vehicles keep right: each is drawn
   * offset from the street centre line to the right of its direction.
   */
  set(
    cars: Float32Array,
    transit: Float32Array,
    toScene: (x: number, y: number) => [number, number],
    level: (x: number, y: number) => number = () => 0,
  ) {
    this.last = () => {
      const k = this.vehicleScale;
      place(this.cars, cars, CAR_STRIDE, () => 2.2, () => SURFACE_Y.road, toScene, level, (rec, i, s, c) => {
        s.set(k, k, k);
        c.copy(pick(PAINT, hash01(rec[i + 4])));
      });
      this.beams.count = this.cars.count;
      place(this.transit, transit, TRANSIT_STRIDE, () => 3, () => SURFACE_Y.road, toScene, level, (rec, i, s, c) => {
        transitStyle(rec[i + 4], s, c);
        s.multiplyScalar(k);
      });
    };
    this.last();
  }

  /**
   * Places people: walkers on the sidewalk, cyclists at the kerb, both on
   * the right of their direction.
   */
  setPeople(
    people: Float32Array,
    toScene: (x: number, y: number) => [number, number],
    level: (x: number, y: number) => number = () => 0,
  ) {
    const n = Math.floor(people.length / PERSON_STRIDE);
    const walk: number[] = [];
    const bike: number[] = [];
    for (let k = 0; k < n; k++) (people[k * PERSON_STRIDE + 4] === 1 ? bike : walk).push(k);
    const select = (ks: number[]) => {
      const out = new Float32Array(ks.length * PERSON_STRIDE);
      ks.forEach((k, j) => out.set(people.subarray(k * PERSON_STRIDE, (k + 1) * PERSON_STRIDE), j * PERSON_STRIDE));
      return out;
    };
    const walkers = select(walk);
    const cyclists = select(bike);
    this.lastPeople = () => {
      const k = this.personScale;
      const style = (rec: Float32Array, i: number, s: THREE.Vector3, c: THREE.Color) => {
        s.set(k, k, k);
        c.copy(pick(CLOTHES, hash01(rec[i + 5], 3)));
      };
      const kind = (rec: Float32Array, i: number) => rec[i + 6];
      place(this.walkers, walkers, PERSON_STRIDE, (r, i) => walkOffsetM(kind(r, i), hash01(r[i + 5], 7)), (r, i) => walkSurfaceY(kind(r, i)), toScene, level, style);
      place(this.cyclists, cyclists, PERSON_STRIDE, (r, i) => bikeOffsetM(kind(r, i)), () => SURFACE_Y.road, toScene, level, style);
    };
    this.lastPeople();
  }
}

const _m = new THREE.Matrix4();
const _q = new THREE.Quaternion();
const _p = new THREE.Vector3();
const _s = new THREE.Vector3();
const _up = new THREE.Vector3(0, 1, 0);
const _c = new THREE.Color();

function place(
  mesh: THREE.InstancedMesh,
  recs: Float32Array,
  stride: number,
  keepRightM: (recs: Float32Array, i: number) => number,
  /** Height of the surface they stand on above the street level. */
  surface: (recs: Float32Array, i: number) => number,
  toScene: (x: number, y: number) => [number, number],
  level: (x: number, y: number) => number,
  style: (recs: Float32Array, i: number, scale: THREE.Vector3, color: THREE.Color) => void,
) {
  const count = Math.min(Math.floor(recs.length / stride), mesh.instanceMatrix.count);
  for (let k = 0; k < count; k++) {
    const r = k * stride;
    const [dx, dy] = [recs[r + 2], recs[r + 3]];
    // Right of travel in simulation coordinates (y north) is (dy, -dx).
    const off = keepRightM(recs, r);
    const [sx, sy] = [recs[r] + dy * off, recs[r + 1] - dx * off];
    const [x, z] = toScene(sx, sy);
    _p.set(x, level(sx, sy) + surface(recs, r), z);
    // Vehicle length runs along scene x; scene z is minus simulation y.
    _q.setFromAxisAngle(_up, Math.atan2(dy, dx));
    style(recs, r, _s, _c);
    mesh.setMatrixAt(k, _m.compose(_p, _q, _s));
    mesh.setColorAt(k, _c);
  }
  mesh.count = count;
  // Send the GPU only the instances in use, not the whole capacity.
  if (count === 0) return;
  for (const [attr, size] of [
    [mesh.instanceMatrix, 16],
    [mesh.instanceColor, 3],
  ] as const) {
    if (!attr) continue;
    attr.clearUpdateRanges();
    attr.addUpdateRange(0, count * size);
    attr.needsUpdate = true;
  }
}
