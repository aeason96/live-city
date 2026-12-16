// Street surfaces: sidewalks, asphalt, lane markings, crossings, a median on
// expressways and street trees. Draws the street records it is given and
// contains no simulation rules.
import * as THREE from "three";
import { MeshBuilder, hash01, liftGeometry } from "./mesh";
import { glowAtNight, poolMaterial } from "./night";

const CAR_FREE = 0;
const LOCAL = 1;
const AVENUE = 2;
const EXPRESSWAY = 3;
const REMOVED = 4;
const ALLEY = 5;

/** Paved width between kerbs, by street kind. An alley is 4 m wall to wall. */
export const CARRIAGEWAY_M = [6, 8, 14, 19, 0, 4];
/** Sidewalk (or shoulder) beyond each kerb, by street kind. */
export const SIDEWALK_M = [0, 2.5, 3.5, 1.5, 0, 0];

const ASPHALT = new THREE.Color(0x55595e);
const PAVING = new THREE.Color(0xd8c9a8);
/** Alleys: worn grey setts, darker than a plaza's paving. */
const SETTS = new THREE.Color(0x8f8a80);
const GUTTER = new THREE.Color(0x6e6a63);
const CONCRETE = new THREE.Color(0xbdbab2);
const SHOULDER = new THREE.Color(0x8b8d8c);
const WHITE = new THREE.Color(0xf1f1ec);
const YELLOW = new THREE.Color(0xe3bd43);
const BARRIER = new THREE.Color(0xc9c7c0);
const SIDE_COLOR = [PAVING, CONCRETE, CONCRETE, SHOULDER, CONCRETE, SETTS];
/** Car-free surfaces: paved wall to wall, never coloured by traffic. */
const PAVED: Record<number, THREE.Color> = { [CAR_FREE]: PAVING, [ALLEY]: SETTS };

interface Marking {
  offset: number;
  width: number;
  color: THREE.Color;
  /** Dash and gap lengths; solid if absent. */
  dash?: [number, number];
}

/** Lane lines across a street, by kind. Offsets are from the centre line. */
const MARKINGS: Marking[][] = [
  [],
  [{ offset: 0, width: 0.35, color: WHITE, dash: [3, 6] }],
  [
    { offset: -0.3, width: 0.25, color: YELLOW },
    { offset: 0.3, width: 0.25, color: YELLOW },
    { offset: -3.6, width: 0.25, color: WHITE, dash: [3, 9] },
    { offset: 3.6, width: 0.25, color: WHITE, dash: [3, 9] },
  ],
  [
    { offset: -1.4, width: 0.3, color: WHITE },
    { offset: 1.4, width: 0.3, color: WHITE },
    { offset: -5.1, width: 0.3, color: WHITE, dash: [4, 10] },
    { offset: 5.1, width: 0.3, color: WHITE, dash: [4, 10] },
    { offset: -9, width: 0.3, color: WHITE },
    { offset: 9, width: 0.3, color: WHITE },
  ],
  [],
  // An alley: a drainage gutter down the middle.
  [{ offset: 0, width: 0.3, color: GUTTER }],
];

/**
 * Layers drawn bottom to top, metres above the street's level; each gets a
 * depth offset so none flicker. Movers stand on the sidewalk or road top.
 */
export const SURFACE_Y = { side: 0.12, road: 0.22, mark: 0.3, barrier: 0.32 };
const Y = SURFACE_Y;

/** Surface materials by layer, shared by every patch of streets. */
const SURFACES = new Map<number, THREE.Material>();
function surface(offset: number): THREE.Material {
  let m = SURFACES.get(offset);
  if (!m) {
    m = new THREE.MeshLambertMaterial({
      vertexColors: true,
      polygonOffset: true,
      polygonOffsetFactor: -offset,
      polygonOffsetUnits: -offset * 4,
    });
    SURFACES.set(offset, m);
  }
  return m;
}

/** One number for the street between nodes a and b, either way round. */
export function pairKey(a: number, b: number): number {
  return Math.min(a, b) * 4294967296 + Math.max(a, b);
}

/** Street record indices by `pairKey`: both directions of a two-way street. */
export function recordsByPair(recs: Uint32Array): Map<number, number[]> {
  const out = new Map<number, number[]>();
  for (let i = 0; i < recs.length / 4; i++) {
    const k = pairKey(recs[4 * i], recs[4 * i + 1]);
    const list = out.get(k);
    if (list) list.push(i);
    else out.set(k, [i]);
  }
  return out;
}

/** How big each junction is, and which streets meet there. */
export interface Junctions {
  /** Half the widest carriageway meeting at each node. */
  radius: Map<number, number>;
  /** The same with its sidewalks. */
  sideRadius: Map<number, number>;
  /** The street records meeting at each node. */
  incident: Map<number, number[]>;
}

/** Junction sizes for every node of `streets` (`[a, b, kind, edge]` records). */
export function junctions(streets: Uint32Array): Junctions {
  const radius = new Map<number, number>();
  const sideRadius = new Map<number, number>();
  const incident = new Map<number, number[]>();
  for (let i = 0; i < streets.length / 4; i++) {
    const kind = streets[4 * i + 2];
    if (kind === REMOVED || streets[4 * i] === streets[4 * i + 1]) continue;
    for (const n of [streets[4 * i], streets[4 * i + 1]]) {
      radius.set(n, Math.max(radius.get(n) ?? 0, CARRIAGEWAY_M[kind] / 2));
      sideRadius.set(n, Math.max(sideRadius.get(n) ?? 0, CARRIAGEWAY_M[kind] / 2 + SIDEWALK_M[kind]));
      const list = incident.get(n) ?? [];
      list.push(i);
      incident.set(n, list);
    }
  }
  return { radius, sideRadius, incident };
}

/**
 * All street meshes for one network. `positions` are node positions in
 * scene x/z; `streets` are `[a, b, kind, edge]` records.
 */
export class Roads {
  readonly group = new THREE.Group();
  private road: THREE.Mesh;
  /** First vertex, vertex count and the incident streets of each junction disc. */
  private discs: { first: number; count: number; pairs: number[]; paved?: THREE.Color }[] = [];
  /** Each street drawn here, by its end nodes, and its asphalt's vertices. */
  private drawn: { pair: number; first: number; count: number }[] = [];

  /**
   * `lift(x, z)` is the street's height at a scene point (zero on flat
   * land); `bridges` flags each street record that crosses water. On
   * hills, surfaces are built from pieces no longer than `step` metres so
   * that they bend with the ground under them.
   *
   * A big town is drawn in patches, so an edit rebuilds only the patches
   * near it: `own` lists the street records this patch draws and
   * `ownNodes` the junctions (all of them by default), and `shared` gives the whole network's
   * junction sizes (see `junctions`), so patches meet seamlessly.
   */
  constructor(
    private readonly streets: Uint32Array,
    pos: (n: number) => [number, number],
    lift: (x: number, z: number) => number = () => 0,
    bridges?: Uint8Array,
    bed: (x: number, z: number) => number = () => 0,
    step = Infinity,
    own?: number[],
    ownNodes?: number[],
    shared: Junctions = junctions(streets),
  ) {
    const count = streets.length / 4;
    const live = (i: number) =>
      streets[4 * i + 2] !== REMOVED && streets[4 * i] !== streets[4 * i + 1];

    // Junction size: the widest street meeting at each node.
    const { radius, sideRadius, incident } = shared;
    // Streets are listed once per direction for two-way streets; count
    // distinct neighbours for junction degree.
    const degree = (n: number) => {
      const others = new Set<number>();
      for (const i of incident.get(n) ?? []) {
        others.add(streets[4 * i] === n ? streets[4 * i + 1] : streets[4 * i]);
      }
      return others.size;
    };

    // Unit vector from node `n` along street record `i`.
    const away = (i: number, n: number): [number, number] => {
      const [a, b] = [streets[4 * i], streets[4 * i + 1]];
      const [nx, nz] = pos(n);
      const [ox, oz] = pos(a === n ? b : a);
      const l = Math.hypot(ox - nx, oz - nz) || 1;
      return [(ox - nx) / l, (oz - nz) / l];
    };
    // Sine of the angle between streets `i` and `j` at node `n`: near 0
    // where one runs straight on into the other.
    const across = (i: number, j: number, n: number) => {
      const [p, q] = [away(i, n), away(j, n)];
      return Math.abs(p[0] * q[1] - p[1] * q[0]);
    };
    const IN_LINE = 0.34; // about 20 degrees

    const pairOf = (i: number) => pairKey(streets[4 * i], streets[4 * i + 1]);
    // Does street `i` run straight on through node `n` into another?
    const through = (i: number, n: number) =>
      (incident.get(n) ?? []).some((j) => pairOf(j) !== pairOf(i) && across(i, j, n) < IN_LINE);
    // Between two paved streets (alleys and car-free streets), which one
    // carries on through a junction and which opens onto it: a street
    // running straight on through outranks one that ends there, then the
    // wider outranks the narrower.
    const rank = (i: number, n: number) => (through(i, n) ? 100 : 0) + CARRIAGEWAY_M[streets[4 * i + 2]];

    // A junction that a paved street (alley or car-free street) runs
    // straight on through, and no street with cars does: the paved one
    // carries on unbroken and every other street opens onto it. Returns
    // the paved street that carries on (the widest), or undefined.
    const pavedThrough = (n: number): number | undefined => {
      let top: number | undefined;
      for (const j of incident.get(n) ?? []) {
        if (!through(j, n)) continue;
        if (!(streets[4 * j + 2] in PAVED)) return undefined;
        if (top === undefined || rank(j, n) > rank(top, n)) top = j;
      }
      return top;
    };

    // Where a street opens onto another at node `n`: how far from the node
    // its surface (and sidewalks) stop, at the near edge of the street it
    // meets (sidewalks included), so that street's sidewalk and paving run
    // on unbroken across its mouth.
    // - An alley opens onto any street but another alley, a car-free
    //   street onto any but another car-free street; between an alley and
    //   a car-free street, the one that ends there (or the narrower) opens
    //   onto the other.
    // - A street with cars opens onto a paved street only where the paved
    //   one carries on through and it does not (see `pavedThrough`).
    // A street it runs straight on into is no mouth. Returns the distance
    // from the node at each offset across the street (offsets as in `band`
    // along record `i` from its first node), so the end follows the edge
    // of a street it meets on the slant.
    const mouthAt = (i: number, n: number): ((off: number) => number) => {
      const kind = streets[4 * i + 2];
      const none = () => 0;
      const paved = kind in PAVED;
      const pt = pavedThrough(n);
      if (!paved && pt === undefined) return none;
      const [d0x, d0z] = away(i, streets[4 * i]);
      const [ux, uz] = away(i, n);
      let best = { t: 0, f: none as (off: number) => number };
      for (const j of incident.get(n) ?? []) {
        const k = streets[4 * j + 2];
        if (pairOf(j) === pairOf(i) || k === kind) continue;
        // Where a paved street carries on through, roads end at it.
        if (paved ? (k in PAVED ? rank(j, n) <= rank(i, n) : pt !== undefined) : pairOf(j) !== pairOf(pt!)) continue;
        const [ex, ez] = away(j, n);
        const c = ex * uz - ez * ux;
        if (Math.abs(c) < IN_LINE) continue;
        const edge = CARRIAGEWAY_M[k] / 2 + SIDEWALK_M[k];
        const t = edge / Math.abs(c);
        const skew = (ex * d0x + ez * d0z) / c;
        if (t > best.t) best = { t, f: (off) => Math.max(0, t - off * skew) };
      }
      return best.f;
    };

    // Where just two streets of different kinds meet nearly in line, one
    // runs straight on into the other: the two meet square, with no round
    // junction disc. Returns the narrower of the two, or undefined.
    const handover = (n: number): number | undefined => {
      if (degree(n) !== 2) return undefined;
      const list = incident.get(n) ?? [];
      const i = list[0];
      const j = list.find((r) => pairKey(streets[4 * r], streets[4 * r + 1]) !== pairKey(streets[4 * i], streets[4 * i + 1]));
      if (j === undefined) return undefined;
      const [ki, kj] = [streets[4 * i + 2], streets[4 * j + 2]];
      if (ki === kj || across(i, j, n) >= IN_LINE) return undefined;
      return CARRIAGEWAY_M[ki] <= CARRIAGEWAY_M[kj] ? i : j;
    };

    const side = new MeshBuilder();
    const road = new MeshBuilder();
    // Alleys and car-free streets: drawn just under the asphalt, so where
    // one runs across a road (a promenade over a roundabout) the road wins.
    const paving = new MeshBuilder();
    const mark = new MeshBuilder();
    const barrier = new MeshBuilder();
    const trees: [number, number, number][] = [];
    const lamps: Lamp[] = [];
    // Two-way streets are listed once per direction but drawn once.
    const drawnPairs = new Set<number>();
    // A band along a segment between two offsets from its centre line.
    const band = (m: MeshBuilder, px: number, pz: number, qx: number, qz: number, off0: number, off1: number, y: number, color: THREE.Color) => {
      const len = Math.hypot(qx - px, qz - pz) || 1;
      const [dx, dz] = [(qx - px) / len, (qz - pz) / len];
      const rows = Math.max(1, Math.ceil(len / step));
      const cols = Math.max(1, Math.ceil((off1 - off0) / step));
      return m.sheet(rows, cols, (r, c) => {
        const [t, o] = [(len * r) / rows, off0 + ((off1 - off0) * c) / cols];
        return [px + dx * t - dz * o, pz + dz * t + dx * o];
      }, y, color);
    };
    const line = (m: MeshBuilder, px: number, pz: number, qx: number, qz: number, width: number, y: number, color: THREE.Color) =>
      band(m, px, pz, qx, qz, -width / 2, width / 2, y, color);

    const records = own ?? Array.from({ length: count }, (_, i) => i);
    for (const i of records) {
      if (!live(i)) continue;
      const [a, b, kind] = [streets[4 * i], streets[4 * i + 1], streets[4 * i + 2]];
      const pair = pairKey(a, b);
      if (drawnPairs.has(pair)) continue;
      drawnPairs.add(pair);
      const [ax, az] = pos(a);
      const [bx, bz] = pos(b);
      const len = Math.hypot(bx - ax, bz - az);
      if (len < 0.01) continue;
      const half = CARRIAGEWAY_M[kind] / 2;
      const sw = SIDEWALK_M[kind];
      const [dx, dz] = [(bx - ax) / len, (bz - az) / len];
      const [nx, nz] = [-dz, dx];
      // Where it opens onto another street its surface stops at that
      // street's edge: the street's sidewalk runs on unbroken across its
      // mouth.
      const [mouthA, mouthB] = [mouthAt(i, a), mouthAt(i, b)];
      const mouth = (n: number) => (n === a ? mouthA(0) : mouthB(0));
      // A strip between two offsets from the centre line, from mouth to mouth.
      const strip = (m: MeshBuilder, off0: number, off1: number, y: number, color: THREE.Color) => {
        if (mouthA(off0) + mouthB(off0) >= len || mouthA(off1) + mouthB(off1) >= len) return;
        const rows = Math.max(1, Math.ceil(len / step));
        const cols = Math.max(1, Math.ceil((off1 - off0) / step));
        m.sheet(rows, cols, (r, c) => {
          const o = off0 + ((off1 - off0) * c) / cols;
          const [t0, t1] = [mouthA(o), len - mouthB(o)];
          const t = t0 + ((t1 - t0) * r) / rows;
          return [ax + dx * t - dz * o, az + dz * t + dx * o];
        }, y, color);
      };
      // Sidewalks either side, tucked a little under the carriageway.
      if (sw > 0) {
        strip(side, half - 0.5, half + sw, Y.side, SIDE_COLOR[kind]);
        strip(side, -half - sw, -half + 0.5, Y.side, SIDE_COLOR[kind]);
      }
      if (kind in PAVED) strip(paving, -half, half, Y.road, PAVED[kind]);
      else {
        const first = road.vertexCount;
        strip(road, -half, half, Y.road, ASPHALT);
        this.drawn.push({ pair, first, count: road.vertexCount - first });
      }

      // Lane lines stop short of junctions but run straight on through
      // the joints of a curve (nodes where just two streets meet).
      const inset = (n: number) => (kind === ALLEY ? mouth(n) : degree(n) === 2 ? 0 : (radius.get(n) ?? 0) + 0.5);
      const t0 = inset(a);
      const t1 = len - inset(b);
      const at = (t: number, off: number): [number, number] => [ax + dx * t + nx * off, az + dz * t + nz * off];

      if (t1 > t0) {
        for (const m of MARKINGS[kind]) {
          const [step, on] = m.dash ? [m.dash[0] + m.dash[1], m.dash[0]] : [t1 - t0, t1 - t0];
          for (let t = t0; t < t1; t += step) {
            const [px, pz] = at(t, m.offset);
            const [qx, qz] = at(Math.min(t + on, t1), m.offset);
            line(mark, px, pz, qx, qz, m.width, Y.mark, m.color);
          }
        }
        if (kind === EXPRESSWAY) {
          const [px, pz] = at(t0, 0);
          const [qx, qz] = at(t1, 0);
          line(barrier, px, pz, qx, qz, 1.2, Y.barrier, BARRIER);
        }
        // Zebra crossings where streets meet, on local streets and avenues.
        if (kind === LOCAL || kind === AVENUE) {
          for (const [node, from, dir] of [[a, t0, 1], [b, t1, -1]] as const) {
            if (degree(node) < 3 || t1 - t0 < 12) continue;
            for (let off = -half + 0.9; off <= half - 0.6; off += 1.2) {
              const [px, pz] = at(from + dir * 0.5, off);
              const [qx, qz] = at(from + dir * 3.5, off);
              line(mark, px, pz, qx, qz, 0.6, Y.mark, WHITE);
            }
          }
        }
      }

      // Street lamps along the kerb, clear of junctions and between the trees.
      const style = LAMPS[kind];
      if (style) {
        // Clear of junctions; at the joints of a curve the lamps run on,
        // one every `spacing` metres on average, wherever they fall.
        const joint = (n: number) => kind !== ALLEY && degree(n) === 2;
        const clear = (n: number) => (kind === ALLEY ? mouth(n) + 3 : joint(n) ? 0 : (sideRadius.get(n) ?? 0) + 3);
        const s1 = len - clear(b);
        // Avenues: halfway between two street trees.
        const s0 =
          kind === AVENUE
            ? (degree(a) === 2 ? 4 : (sideRadius.get(a) ?? 0) + 4) + 7
            : clear(a) + (joint(a) ? hash01(ax, az, 5) * style.spacing : Math.min(style.spacing / 2, Math.max(0, (s1 - clear(a)) / 2)));
        let k = 0;
        for (let t = s0; t <= s1; t += style.spacing, k++) {
          const sides = style.place === "both" ? [-1, 1] : style.place === "centre" ? [0] : [(k + i) % 2 ? 1 : -1];
          for (const sgn of sides) {
            const off = sgn * style.off(half);
            const [px, pz] = at(t, off);
            // The arm reaches over the road: towards the centre line, or
            // along the normal for a lamp in the middle.
            const [vx, vz] = sgn === 0 ? [nx, nz] : [-sgn * nx, -sgn * nz];
            lamps.push({ x: px, z: pz, yaw: Math.atan2(-vz, vx), vx, vz, kind });
          }
        }
      }

      // Street trees: in pits at the kerb edge of an avenue's sidewalks,
      // and down the middle of a car-free street (paved wall to wall, so
      // there is no room beside the buildings).
      if ((kind === CAR_FREE || kind === AVENUE) && !bridges?.[i]) {
        const sides = kind === CAR_FREE ? [0] : [-1, 1];
        const off = kind === CAR_FREE ? 0 : half + TREE_PIT_M;
        const treeInset = (n: number) => (degree(n) === 2 ? 4 : (sideRadius.get(n) ?? 0) + 4);
        const s0 = treeInset(a);
        const s1 = len - treeInset(b);
        for (let t = s0; t <= s1; t += 14) {
          for (const sgn of sides) {
            const [px, pz] = at(t, sgn * off);
            trees.push([px, pz, hash01(px, pz)]);
          }
        }
      }
    }

    // Junction discs round off corners and fill the gaps between streets:
    // rings from `r1` in to `r0`, fine enough to follow the ground.
    const SIDES = 20;
    const disc = (m: MeshBuilder, x: number, z: number, r0: number, r1: number, y: number, color: THREE.Color) =>
      m.sheet(Math.max(1, Math.ceil((r1 - r0) / step)), SIDES, (r, c) => {
        const rows = Math.max(1, Math.ceil((r1 - r0) / step));
        const rad = r1 - ((r1 - r0) * r) / rows;
        const ang = (-c / SIDES) * Math.PI * 2;
        return [x + rad * Math.cos(ang), z + rad * Math.sin(ang)];
      }, y, color);
    // Nodes in ascending order, so the mesh never depends on map order.
    for (const n of [...(ownNodes ?? incident.keys())].sort((p, q) => p - q)) {
      const list = incident.get(n)!;
      const [x, z] = pos(n);
      // One street running on into another: only fill the sliver of a
      // slight bend, under both, in the narrower street's colours.
      const narrow = handover(n);
      if (narrow !== undefined) {
        const others = list.filter((i) => streets[4 * i + 2] !== streets[4 * narrow + 2]);
        const k = streets[4 * narrow + 2];
        const half = CARRIAGEWAY_M[k] / 2;
        disc(side, x, z, 0, half, Y.side, PAVED[k] ?? ASPHALT);
        const sideOf = (r: number) => CARRIAGEWAY_M[streets[4 * r + 2]] / 2 + SIDEWALK_M[streets[4 * r + 2]];
        const sw = Math.min(sideOf(narrow), ...others.map(sideOf));
        if (sw > half) disc(side, x, z, half, sw, Y.side, CONCRETE);
        continue;
      }
      // A junction of paved streets, or one a paved street runs straight
      // through, is paved like the street that carries on through (else
      // the widest), so a narrower lane or a road ending there is not
      // overhung.
      const kinds = list.map((i) => streets[4 * i + 2]);
      const pt = pavedThrough(n);
      const top =
        pt ?? (kinds.every((k) => k in PAVED) ? list.reduce((p, q) => (rank(q, n) > rank(p, n) ? q : p), list[0]) : undefined);
      if (top !== undefined) {
        disc(paving, x, z, 0, CARRIAGEWAY_M[streets[4 * top + 2]] / 2, Y.road, PAVED[streets[4 * top + 2]]);
        continue;
      }
      const sr = sideRadius.get(n)!;
      const r = radius.get(n)!;
      if (sr > r) disc(side, x, z, Math.max(0, r - 0.5), sr, Y.side, CONCRETE);
      const first = road.vertexCount;
      disc(road, x, z, 0, r, Y.road, ASPHALT);
      const pairs = list.map((i) => pairKey(streets[4 * i], streets[4 * i + 1]));
      this.discs.push({ first, count: road.vertexCount - first, pairs });
    }

    // Bridges: a deck slab with parapets, on piers down to the bed.
    const deck = new MeshBuilder();
    if (bridges) {
      for (const i of records) {
        if (!bridges[i] || !live(i)) continue;
        const [a, b, kind] = [streets[4 * i], streets[4 * i + 1], streets[4 * i + 2]];
        bridge(deck, pos(a), pos(b), CARRIAGEWAY_M[kind] / 2 + SIDEWALK_M[kind] + 0.5, lift, bed);
      }
    }

    const add = (b: MeshBuilder, mat: THREE.Material, shadows = true, draped = true) => {
      if (b.vertexCount === 0) return undefined;
      const geo = b.geometry();
      if (draped) {
        liftGeometry(geo, lift);
        geo.computeVertexNormals();
      }
      const mesh = new THREE.Mesh(geo, mat);
      mesh.receiveShadow = shadows;
      this.group.add(mesh);
      return mesh;
    };
    add(side, surface(1));
    const deckMesh = add(deck, new THREE.MeshLambertMaterial({ vertexColors: true }), true, false);
    if (deckMesh) deckMesh.castShadow = true;
    const roadGeo = road.geometry();
    liftGeometry(roadGeo, lift);
    roadGeo.computeVertexNormals();
    this.road = new THREE.Mesh(roadGeo, surface(2));
    this.road.receiveShadow = true;
    this.group.add(this.road);
    add(paving, surface(1.5));
    add(mark, surface(3));
    const wall = add(barrier, surface(4));
    if (wall) wall.castShadow = true;
    if (trees.length) this.group.add(streetTrees(trees, lift));
    if (lamps.length) this.group.add(...streetLamps(lamps, lift));
  }

  /**
   * Colours the asphalt by street kind, or by daily car volume per edge
   * when given: green when quiet, through yellow, to red on the busiest
   * street. Streets no car used are pale grey; car-free streets and alleys
   * keep their paving. `recs` are the network's current street records
   * (a patch built before an edit elsewhere still finds its streets in
   * them by their end nodes), `byPair` their indices by `pairKey`.
   */
  color(volume: Uint32Array | undefined, recs: Uint32Array = this.streets, byPair: Map<number, number[]> = recordsByPair(recs)) {
    const colors = this.road.geometry.getAttribute("color") as THREE.BufferAttribute;
    let max = 1;
    if (volume) for (let i = 0; i < recs.length / 4; i++) max = Math.max(max, volume[recs[4 * i + 3]] ?? 0);
    const vol = (i: number) => (volume ? (volume[recs[4 * i + 3]] ?? 0) : 0);
    const streetColor = (i: number, out: THREE.Color) => {
      const kind = recs[4 * i + 2];
      if (kind in PAVED) return out.copy(PAVED[kind]);
      if (!volume) return out.copy(ASPHALT);
      const v = vol(i);
      if (v === 0) return out.set(0xa3a7ab);
      return out.setHSL((1 - Math.sqrt(v / max)) * 0.33, 0.75, 0.45);
    };
    const c = new THREE.Color();
    const fill = (first: number, n: number) => {
      for (let v = first; v < first + n; v++) colors.setXYZ(v, c.r, c.g, c.b);
    };
    // A two-way street takes the colour of its busier direction.
    const busiest = (list: number[]) => list.reduce((best, i) => (best < 0 || vol(i) > vol(best) ? i : best), -1);
    for (const d of this.drawn) {
      const list = byPair.get(d.pair);
      if (!list?.length || d.count === 0) continue;
      streetColor(busiest(list), c);
      fill(d.first, d.count);
    }
    // A junction takes the colour of its busiest street.
    for (const d of this.discs) {
      if (d.paved) c.copy(d.paved);
      else if (!volume) c.copy(ASPHALT);
      else {
        const list = d.pairs.flatMap((p) => byPair.get(p) ?? []).filter((i) => !(recs[4 * i + 2] in PAVED));
        if (list.length) streetColor(busiest(list), c);
        else c.copy(ASPHALT);
      }
      fill(d.first, d.count);
    }
    colors.needsUpdate = true;
  }

  dispose() {
    this.group.traverse((o) => {
      if (o instanceof THREE.Mesh) {
        if (!SHARED.has(o.geometry)) o.geometry.dispose();
        const mat = o.material as THREE.Material;
        if (![...SURFACES.values()].includes(mat) && !SHARED.has(mat)) mat.dispose();
      }
    });
  }
}

/** Instanced trees: a trunk and a rounded crown, sized and tinted by `t`. */
/** Street trees stand this far from the kerb, metres. */
export const TREE_PIT_M = 0.6;
/** Crown radius of a street tree at its widest, before per-tree scaling. */
export const TREE_CROWN_M = 2.3;
/**
 * Height of the bottom of a street tree's crown: above shop awnings (3.3 m)
 * and the roof of a bus, so it overhangs neither people nor traffic.
 */
export const TREE_CROWN_BASE_M = 4;
/** Per-tree size varies within these factors: across, and in height. */
const TREE_SPREAD: [number, number] = [0.9, 1.05];
const TREE_HEIGHT: [number, number] = [0.92, 1.2];

/**
 * How far a street tree's crown can reach from its trunk, metres: from a
 * pit at the kerb of an avenue it stays clear of the building line.
 */
export function treeReachM(): number {
  return TREE_CROWN_M * TREE_SPREAD[1];
}

/** Lowest a street tree's crown can hang, metres. */
export function treeClearanceM(): number {
  return TREE_CROWN_BASE_M * TREE_HEIGHT[0];
}

function streetTrees(spots: [number, number, number][], lift: (x: number, z: number) => number): THREE.InstancedMesh {
  return treeMesh(spots.map(([x, z, t]) => [x, z, t, lift(x, z), 1]));
}

/**
 * Instanced trees, each `[x, z, t, y, size]` in scene metres: standing on
 * the ground at height `y`, varied by `t` in [0, 1), and scaled by `size`
 * (1 for a street tree).
 */
export function treeMesh(spots: [number, number, number, number, number][]): THREE.InstancedMesh {
  const b = new MeshBuilder();
  const trunk = new THREE.Color(0x6b5340);
  b.walls(-0.2, -0.2, 0.2, 0.2, 0, TREE_CROWN_BASE_M + 1, trunk);
  // An octahedron-like crown: two eight-sided pyramids.
  const crown = new THREE.Color(0xffffff);
  const r = TREE_CROWN_M;
  const [lo, mid, hi] = [TREE_CROWN_BASE_M, TREE_CROWN_BASE_M + 2.2, TREE_CROWN_BASE_M + 6];
  const ring: [number, number][] = [];
  for (let i = 0; i < 8; i++) ring.push([r * Math.cos((i * Math.PI) / 4), r * Math.sin((i * Math.PI) / 4)]);
  for (let i = 0; i < 8; i++) {
    const [p, q] = [ring[i], ring[(i + 1) % 8]];
    b.poly([[q[0], mid, q[1]], [p[0], mid, p[1]], [0, hi, 0]], crown);
    b.poly([[p[0], mid, p[1]], [q[0], mid, q[1]], [0, lo, 0]], crown);
  }
  const geo = b.geometry();
  // The trunk keeps its colour; the crown takes each tree's green.
  const mesh = new THREE.InstancedMesh(geo, new THREE.MeshLambertMaterial({ vertexColors: true }), spots.length);
  const m = new THREE.Matrix4();
  const q = new THREE.Quaternion();
  const up = new THREE.Vector3(0, 1, 0);
  const c = new THREE.Color();
  spots.forEach(([x, z, t, y, size], i) => {
    const across = (TREE_SPREAD[0] + (TREE_SPREAD[1] - TREE_SPREAD[0]) * t) * size;
    const tall = (TREE_HEIGHT[0] + (TREE_HEIGHT[1] - TREE_HEIGHT[0]) * t) * size;
    q.setFromAxisAngle(up, t * Math.PI);
    m.compose(new THREE.Vector3(x, y, z), q, new THREE.Vector3(across, tall, across));
    mesh.setMatrixAt(i, m);
    mesh.setColorAt(i, c.setHSL(0.24 + 0.08 * t, 0.45, 0.32 + 0.08 * t));
  });
  mesh.castShadow = true;
  mesh.receiveShadow = true;
  return mesh;
}

const DECK = new THREE.Color(0xb9b4aa);
const PIER = new THREE.Color(0xa49f95);

/**
 * A bridge between scene points a and b, `half` metres either side of the
 * centre line: the slab under the road, parapets, and a pier every 30 m.
 */
function bridge(
  b: MeshBuilder,
  [ax, az]: [number, number],
  [bx, bz]: [number, number],
  half: number,
  lift: (x: number, z: number) => number,
  bed: (x: number, z: number) => number,
) {
  const len = Math.hypot(bx - ax, bz - az);
  if (len < 0.5) return;
  const [dx, dz] = [(bx - ax) / len, (bz - az) / len];
  const [nx, nz] = [-dz * half, dx * half];
  const [ha, hb] = [lift(ax, az), lift(bx, bz)];
  const P = (x: number, y: number, z: number): [number, number, number] => [x, y, z];
  const slab = 1.4;
  for (const s of [1, -1]) {
    const [pax, paz, pbx, pbz] = [ax + s * nx, az + s * nz, bx + s * nx, bz + s * nz];
    // Side of the slab, and a parapet above the sidewalk.
    b.face([P(pax, ha - slab, paz), P(pbx, hb - slab, pbz), P(pbx, hb + 1.1, pbz), P(pax, ha + 1.1, paz)], DECK, [s * nx, 0, s * nz]);
    const [qax, qaz, qbx, qbz] = [ax + s * (nx - 0.3 * (nx / half)), az + s * (nz - 0.3 * (nz / half)), bx + s * (nx - 0.3 * (nx / half)), bz + s * (nz - 0.3 * (nz / half))];
    b.face([P(qax, ha, qaz), P(qbx, hb, qbz), P(qbx, hb + 1.1, qbz), P(qax, ha + 1.1, qaz)], DECK, [-s * nx, 0, -s * nz]);
    b.face([P(pax, ha + 1.1, paz), P(pbx, hb + 1.1, pbz), P(qbx, hb + 1.1, qbz), P(qax, ha + 1.1, qaz)], DECK, [0, 1, 0]);
  }
  b.face(
    [P(ax + nx, ha - slab, az + nz), P(bx + nx, hb - slab, bz + nz), P(bx - nx, hb - slab, bz - nz), P(ax - nx, ha - slab, az - nz)],
    PIER,
    [0, -1, 0],
  );
  const piers = Math.floor(len / 30);
  for (let k = 1; k <= piers; k++) {
    const t = k / (piers + 1);
    const [x, z] = [ax + (bx - ax) * t, az + (bz - az) * t];
    const top = ha + (hb - ha) * t - slab;
    const foot = bed(x, z) - 1;
    if (top - foot < 2) continue;
    // A wall-like pier across the bridge, 2.4 m thick along it.
    const w = Math.min(half * 0.7, 6) / half;
    const corner = (u: number, v: number): [number, number] => [x + dx * 1.2 * u + nx * w * v, z + dz * 1.2 * u + nz * w * v];
    const ring = [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)];
    for (let e = 0; e < 4; e++) {
      const [p, q] = [ring[e], ring[(e + 1) % 4]];
      const [mx, mz] = [(p[0] + q[0]) / 2 - x, (p[1] + q[1]) / 2 - z];
      b.face([P(p[0], foot, p[1]), P(q[0], foot, q[1]), P(q[0], top, q[1]), P(p[0], top, p[1])], PIER, [mx, 0, mz]);
    }
  }
}

/** A street lamp to place: where, which way its arm points, and its street's kind. */
interface Lamp {
  x: number;
  z: number;
  yaw: number;
  /** Unit direction the arm reaches, scene x/z. */
  vx: number;
  vz: number;
  kind: number;
}

interface LampStyle {
  /** Metres between lamps along the street. */
  spacing: number;
  /** One side, alternating; both sides; or down the middle. */
  place: "stagger" | "both" | "centre";
  /** Distance from the centre line, given half the carriageway's width. */
  off: (half: number) => number;
  /** Height of the lamp, its arm's reach, and the radius of the pool of light it throws. */
  height: number;
  arm: number;
  pool: number;
}

/**
 * Lamps by street kind: tall lamps on arms along local streets and
 * avenues, double-armed masts down an expressway's median, low lantern
 * posts on car-free streets and small wall lamps in alleys.
 */
const LAMPS: (LampStyle | undefined)[] = [
  { spacing: 24, place: "stagger", off: (h) => Math.max(1, h - 0.8), height: 4.2, arm: 0, pool: 6 },
  { spacing: 32, place: "stagger", off: (h) => h + 0.5, height: 7, arm: 1.6, pool: 7.5 },
  { spacing: 28, place: "both", off: (h) => h + 0.5, height: 9, arm: 2.2, pool: 9.5 },
  { spacing: 45, place: "centre", off: () => 0, height: 12, arm: 4.5, pool: 12 },
  undefined,
  { spacing: 18, place: "stagger", off: (h) => h - 0.2, height: 3.6, arm: 0.5, pool: 4.5 },
];

/** Materials and geometries every patch of streets shares: never freed with a patch. */
const SHARED = new Set<object>();
const LAMP_METAL = new THREE.Color(0x3c4046);
const LAMP_LIGHT = new THREE.Color(0xfff1d6);

let lampMat: THREE.Material | undefined;
let pool: { geo: THREE.BufferGeometry; mat: THREE.Material } | undefined;
const lampGeos = new Map<number, THREE.BufferGeometry>();

/** A lamp of `style`, standing at the origin with its arm along +x. */
function lampGeometry(style: LampStyle): THREE.BufferGeometry {
  const b = new MeshBuilder();
  const { height: h, arm } = style;
  b.walls(-0.09, -0.09, 0.09, 0.09, 0, h, LAMP_METAL);
  const head = (x: number) => {
    b.box(x - 0.35, -0.18, x + 0.35, 0.18, h - 0.05, h + 0.12, LAMP_METAL);
    // The lit glass under the head, facing down.
    b.glow = [2.6, 2.2, 1.6];
    b.poly([[x - 0.3, h - 0.08, -0.15], [x + 0.3, h - 0.08, -0.15], [x + 0.3, h - 0.08, 0.15], [x - 0.3, h - 0.08, 0.15]], LAMP_LIGHT);
    b.glow = null;
  };
  if (arm === 0) {
    // A lantern on top of a post, lit all round.
    b.glow = [2.2, 1.8, 1.2];
    b.box(-0.22, -0.22, 0.22, 0.22, h, h + 0.5, LAMP_LIGHT);
    b.glow = null;
    b.box(-0.28, -0.28, 0.28, 0.28, h + 0.5, h + 0.6, LAMP_METAL);
  } else {
    const both = style.place === "centre";
    b.box(both ? -arm : 0, -0.05, arm, 0.05, h + 0.05, h + 0.13, LAMP_METAL);
    head(arm - 0.3);
    if (both) head(-arm + 0.3);
  }
  return b.geometry();
}

/**
 * Street lamps (one instanced mesh per kind of lamp) and the pools of
 * light they throw on the ground at night (one more).
 */
function streetLamps(lamps: Lamp[], lift: (x: number, z: number) => number): THREE.Object3D[] {
  if (!lampMat) {
    const m = new THREE.MeshLambertMaterial({ vertexColors: true });
    glowAtNight(m);
    SHARED.add((lampMat = m));
  }
  if (!pool) {
    const geo = new THREE.PlaneGeometry(2, 2).rotateX(-Math.PI / 2);
    pool = { geo, mat: poolMaterial() };
    SHARED.add(geo).add(pool.mat);
  }
  const out: THREE.Object3D[] = [];
  const m = new THREE.Matrix4();
  const q = new THREE.Quaternion();
  const up = new THREE.Vector3(0, 1, 0);
  const one = new THREE.Vector3(1, 1, 1);
  const p = new THREE.Vector3();
  const spots: [number, number, number, number][] = [];
  for (const kind of [...new Set(lamps.map((l) => l.kind))].sort((x, y) => x - y)) {
    const style = LAMPS[kind]!;
    let geo = lampGeos.get(kind);
    if (!geo) {
      SHARED.add((geo = lampGeometry(style)));
      lampGeos.set(kind, geo);
    }
    const mine = lamps.filter((l) => l.kind === kind);
    const mesh = new THREE.InstancedMesh(geo, lampMat, mine.length);
    mine.forEach((l, i) => {
      const y = lift(l.x, l.z) + SURFACE_Y.side;
      q.setFromAxisAngle(up, l.yaw);
      mesh.setMatrixAt(i, m.compose(p.set(l.x, y, l.z), q, one));
      const reach = style.arm === 0 ? [0] : style.place === "centre" ? [style.arm - 0.3, -style.arm + 0.3] : [style.arm - 0.3];
      for (const r of reach) {
        const [x, z] = [l.x + l.vx * r, l.z + l.vz * r];
        spots.push([x, lift(x, z) + SURFACE_Y.barrier + 0.05, z, style.pool]);
      }
    });
    mesh.castShadow = true;
    mesh.computeBoundingSphere();
    out.push(mesh);
  }
  const pools = new THREE.InstancedMesh(pool.geo, pool.mat, spots.length);
  spots.forEach(([x, y, z, r], i) => pools.setMatrixAt(i, m.compose(p.set(x, y, z), q.identity(), new THREE.Vector3(r, 1, r))));
  pools.computeBoundingSphere();
  pools.renderOrder = 1;
  out.push(pools);
  return out;
}
