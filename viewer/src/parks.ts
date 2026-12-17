// Parks: lots the player keeps green, and open ground a park spreads
// over off the lots (triangles of the park's exact shape). Park pieces that touch are drawn as one
// park: a continuous lawn, a path network that links every lot and
// enters from the street at the ends of each run of lots, a clearing with
// benches near the middle (a pond ringed by a path in a big park), and
// trees over the rest. Looks only: what a park does (rents, visits,
// upkeep) is in the simulation.
import * as THREE from "three";
import { MeshBuilder, hash01, type V3 } from "./mesh";
import { treeMesh } from "./roads";
import { PATH_HALF_M, heartSpot, outsideCircle } from "./parkHeart";

/**
 * Floats per park record in `Sim.parks`: four corners, then 0 for a lot
 * or 1 for a triangle of open ground (its last corner given twice).
 */
export const PARK_STRIDE = 9;

const GRASS = new THREE.Color(0x4f8f3a);
const GRASS_DARK = new THREE.Color(0x468434);
const GRAVEL = new THREE.Color(0xc9b994);
const BENCH = new THREE.Color(0x7a5a3c);
const WATER = new THREE.Color(0x4a7fa8);
/** Grass, paths and water sit this far above the ground, metres. */
const LAWN_Y = 0.16;
const PATH_Y = 0.2;
const WATER_Y = 0.22;
/** Grass and paths are draped over the ground in pieces about this long, metres. */
const CELL_M = 4;
/** A park at least this big (m²) gets a pond in the middle. */
const POND_AREA_M2 = 2500;
/** Trees are tried on a jittered grid this fine, metres. */
const TREE_STEP_M = 5;
/** Share of the spots tried that get a tree: the rest is open lawn. */
const TREE_SHARE = 0.55;
/** A park tree stands at least this far inside the park, so its crown stays over it, metres. */
const CROWN_IN_M = 3.5;
/** Park trees are bigger than street trees: they have room to spread. */
const PARK_TREE_SIZE = 1.35;
/** Lot corners closer than this are the same point, metres. */
const SAME_M = 1;
/** Open ground this close to another piece of park is part of it, metres. */
const OPEN_TOUCH_M = 1.5;
/** A run of lots along a street longer than this gets an entrance in its middle too. */
const LONG_RUN = 6;

type P = [number, number];

interface Lot {
  /** Corners; a triangle of open ground repeats its last. */
  c: [P, P, P, P];
  /** Open ground off the lots: no street, so no entrance. */
  open: boolean;
  centre: P;
  frontMid: P;
  area: number;
}

const near = (a: P, b: P, d = SAME_M) => Math.hypot(a[0] - b[0], a[1] - b[1]) < d;
const dist = (a: P, b: P) => Math.hypot(a[0] - b[0], a[1] - b[1]);

/** Distance from p to the segment a-b. */
function toSegment(p: P, a: P, b: P): number {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const len2 = dx * dx + dy * dy || 1;
  const t = Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2));
  return Math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy);
}

/** Whether p lies inside the convex quad c. */
function inQuad(p: P, c: P[]): boolean {
  let sign = 0;
  for (let k = 0; k < 4; k++) {
    const [a, b] = [c[k], c[(k + 1) % 4]];
    const s = Math.sign((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]));
    if (s && sign && s !== sign) return false;
    if (s) sign = s;
  }
  return true;
}

/** Area of the triangle a-b-c. */
const triArea = (a: P, b: P, c: P) => Math.abs((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])) / 2;

/** Adds a flat polygon facing up, whichever way its corners wind. */
function upward(b: MeshBuilder, corners: V3[], color: THREE.Color) {
  const [a, p, q] = corners;
  const ny = (p[2] - a[2]) * (q[0] - a[0]) - (p[0] - a[0]) * (q[2] - a[2]);
  b.poly(ny >= 0 ? corners : [...corners].reverse(), color);
}

/** How far apart two convex quads are: 0 if they overlap. */
function quadGap(a: P[], b: P[]): number {
  if (a.some((p) => inQuad(p, b)) || b.some((p) => inQuad(p, a))) return 0;
  let gap = Infinity;
  for (const [x, y] of [
    [a, b],
    [b, a],
  ]) {
    for (const p of x) for (let k = 0; k < 4; k++) gap = Math.min(gap, toSegment(p, y[k], y[(k + 1) % 4]));
  }
  return gap;
}

/**
 * Park pieces that touch, as one park each: its pieces, and the links of
 * a spanning tree over them (nearest centres first). Lots touch where
 * corners meet; open ground (`open`) touches anything within
 * {@link OPEN_TOUCH_M}.
 */
export function parkGroups(lots: { c: P[]; centre: P; open?: boolean }[]): { members: number[]; links: [number, number][] }[] {
  const touching = (a: { c: P[]; open?: boolean }, b: { c: P[]; open?: boolean }) =>
    a.c.some((p) => b.c.some((q) => near(p, q))) || ((a.open || b.open) && quadGap(a.c, b.c) <= OPEN_TOUCH_M);
  // Pieces that touch, found through a grid (a big park has hundreds of
  // pieces), then joined nearest centres first (Kruskal).
  const grid = new Grid(lots.map((l) => l.c), OPEN_TOUCH_M + SAME_M);
  const pairs: [number, number, number][] = [];
  for (let i = 0; i < lots.length; i++) {
    for (const j of grid.near(lots[i].c, OPEN_TOUCH_M + SAME_M)) {
      if (j > i && touching(lots[i], lots[j])) pairs.push([dist(lots[i].centre, lots[j].centre), i, j]);
    }
  }
  pairs.sort((x, y) => x[0] - y[0] || x[1] - y[1] || x[2] - y[2]);
  const root = lots.map((_, i) => i);
  const find = (i: number): number => (root[i] === i ? i : (root[i] = find(root[i])));
  const tree: [number, number][] = [];
  for (const [, i, j] of pairs) {
    if (find(i) === find(j)) continue;
    root[find(i)] = find(j);
    tree.push([i, j]);
  }
  const byRoot = new Map<number, { members: number[]; links: [number, number][] }>();
  for (let i = 0; i < lots.length; i++) {
    const r = find(i);
    if (!byRoot.has(r)) byRoot.set(r, { members: [], links: [] });
    byRoot.get(r)!.members.push(i);
  }
  for (const l of tree) byRoot.get(find(l[0]))!.links.push(l);
  return [...byRoot.values()];
}

/** Pieces of park bucketed by where they lie, to find those near a point or piece quickly. */
class Grid {
  private cells = new Map<string, number[]>();
  constructor(
    private quads: P[][],
    pad: number,
    private size = 10,
  ) {
    quads.forEach((q, i) => {
      const [x0, y0, x1, y1] = this.box(q, pad);
      for (let gx = x0; gx <= x1; gx++) {
        for (let gy = y0; gy <= y1; gy++) {
          const k = `${gx},${gy}`;
          const list = this.cells.get(k);
          if (list) list.push(i);
          else this.cells.set(k, [i]);
        }
      }
    });
  }

  private box(q: P[], pad: number): [number, number, number, number] {
    const xs = q.map((p) => p[0]);
    const ys = q.map((p) => p[1]);
    const g = (v: number) => Math.floor(v / this.size);
    return [g(Math.min(...xs) - pad), g(Math.min(...ys) - pad), g(Math.max(...xs) + pad), g(Math.max(...ys) + pad)];
  }

  /** Pieces whose padded box shares a grid cell with quad `q`'s padded box. */
  near(q: P[], pad: number): Set<number> {
    const out = new Set<number>();
    const [x0, y0, x1, y1] = this.box(q, pad);
    for (let gx = x0; gx <= x1; gx++) for (let gy = y0; gy <= y1; gy++) for (const i of this.cells.get(`${gx},${gy}`) ?? []) out.add(i);
    return out;
  }

  /** Whether point p lies on any of the pieces `keep` allows. */
  inside(p: P, keep: (i: number) => boolean = () => true): boolean {
    const list = this.cells.get(`${Math.floor(p[0] / this.size)},${Math.floor(p[1] / this.size)}`) ?? [];
    return list.some((i) => keep(i) && inQuad(p, this.quads[i]));
  }
}

/**
 * Links that join `lots` into one path network, given the links they
 * already have: Kruskal over the shortest gaps between centres.
 */
function bridges<T extends { centre: P }>(lots: T[], have: [number, number][]): [T, T][] {
  const root = lots.map((_, i) => i);
  const find = (i: number): number => (root[i] === i ? i : (root[i] = find(root[i])));
  for (const [i, j] of have) root[find(i)] = find(j);
  const pairs: [number, number, number][] = [];
  for (let i = 0; i < lots.length; i++) for (let j = i + 1; j < lots.length; j++) pairs.push([dist(lots[i].centre, lots[j].centre), i, j]);
  pairs.sort((a, b) => a[0] - b[0]);
  const out: [T, T][] = [];
  for (const [, i, j] of pairs) {
    if (find(i) === find(j)) continue;
    root[find(i)] = find(j);
    out.push([lots[i], lots[j]]);
  }
  return out;
}

/**
 * Every park in `records` (see {@link PARK_STRIDE}), with corners in
 * simulation metres: front start, front end, back end, back start.
 */
export function buildParks(
  records: Float32Array,
  toScene: (x: number, y: number) => [number, number],
  ground: (x: number, y: number) => number = () => 0,
): THREE.Group {
  const group = new THREE.Group();
  const lots: Lot[] = [];
  for (let i = 0; i + PARK_STRIDE <= records.length; i += PARK_STRIDE) {
    const r = records;
    const c: [P, P, P, P] = [
      [r[i], r[i + 1]],
      [r[i + 2], r[i + 3]],
      [r[i + 4], r[i + 5]],
      [r[i + 6], r[i + 7]],
    ];
    const open = r[i + 8] === 1;
    const frontMid: P = [(c[0][0] + c[1][0]) / 2, (c[0][1] + c[1][1]) / 2];
    if (open) {
      // A triangle of the park's exact shape: slivers are still lawn.
      const area = triArea(c[0], c[1], c[2]);
      if (area < 0.01) continue;
      const centre: P = [(c[0][0] + c[1][0] + c[2][0]) / 3, (c[0][1] + c[1][1] + c[2][1]) / 3];
      lots.push({ c, open, centre, frontMid, area });
      continue;
    }
    const width = dist(c[0], c[1]);
    const depth = dist(c[0], c[3]);
    if (width < 1 || depth < 1) continue;
    lots.push({
      c,
      open,
      centre: [(c[0][0] + c[1][0] + c[2][0] + c[3][0]) / 4, (c[0][1] + c[1][1] + c[2][1] + c[3][1]) / 4],
      frontMid,
      area: width * depth,
    });
  }
  if (!lots.length) return group;
  const at = ([x, y]: P, lift: number): V3 => {
    const [sx, sz] = toScene(x, y);
    return [sx, ground(x, y) + lift, sz];
  };
  const b = new MeshBuilder();
  const trees: [number, number, number, number, number][] = [];

  /** A gravel strip from a to q, draped on the ground. */
  const path = (a: P, q: P) => {
    const len = dist(a, q);
    if (len < 0.1) return;
    const [ux, uy] = [(q[0] - a[0]) / len, (q[1] - a[1]) / len];
    const [nx, ny] = [-uy * PATH_HALF_M, ux * PATH_HALF_M];
    const steps = Math.max(1, Math.round(len / CELL_M));
    for (let s = 0; s < steps; s++) {
      // The ends run on a little, so joins and corners have no gaps.
      const t0 = (s * len) / steps - (s ? 0 : PATH_HALF_M);
      const t1 = ((s + 1) * len) / steps + (s === steps - 1 ? PATH_HALF_M : 0);
      const p0: P = [a[0] + ux * t0, a[1] + uy * t0];
      const p1: P = [a[0] + ux * t1, a[1] + uy * t1];
      upward(
        b,
        [
          at([p0[0] + nx, p0[1] + ny], PATH_Y),
          at([p1[0] + nx, p1[1] + ny], PATH_Y),
          at([p1[0] - nx, p1[1] - ny], PATH_Y),
          at([p0[0] - nx, p0[1] - ny], PATH_Y),
        ],
        GRAVEL,
      );
    }
  };
  /** A flat round patch of `color` at `lift`. */
  const disc = (c: P, r: number, lift: number, color: THREE.Color) => {
    const ring: V3[] = [];
    for (let k = 0; k < 16; k++) {
      const a = (k * Math.PI) / 8;
      ring.push(at([c[0] + r * Math.cos(a), c[1] + r * Math.sin(a)], lift));
    }
    upward(b, ring, color);
  };
  const bench = (p: P, dir: P) => {
    const [a, q] = [at([p[0] - dir[0] * 0.9, p[1] - dir[1] * 0.9], 0), at([p[0] + dir[0] * 0.9, p[1] + dir[1] * 0.9], 0)];
    const h = Math.max(a[1], q[1]);
    b.wall(a[0], a[2], q[0], q[2], h, h + 0.45, BENCH);
    b.wall(q[0], q[2], a[0], a[2], h, h + 0.45, BENCH);
  };

  /** Plain lawn over the triangle a-b-c, cut into pieces about {@link CELL_M} long to drape on the ground. */
  const lawnTriangle = (a: P, q: P, c: P) => {
    const n = Math.max(1, Math.ceil(Math.max(dist(a, q), dist(q, c), dist(c, a)) / CELL_M));
    // Barycentric grid: point (i, j) is a + (q - a) i/n + (c - a) j/n.
    const pt = (i: number, j: number): V3 => at([a[0] + ((q[0] - a[0]) * i + (c[0] - a[0]) * j) / n, a[1] + ((q[1] - a[1]) * i + (c[1] - a[1]) * j) / n], LAWN_Y);
    for (let i = 0; i < n; i++) {
      for (let j = 0; i + j < n; j++) {
        upward(b, [pt(i, j), pt(i + 1, j), pt(i, j + 1)], GRASS);
        if (i + j + 2 <= n) upward(b, [pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1)], GRASS);
      }
    }
  };

  const pieces = new Grid(
    lots.map((l) => l.c),
    0,
  );
  /** Tree spots on open ground already given to a triangle. */
  const claimed = new Set<string>();
  for (const { members, links } of parkGroups(lots)) {
    const mine = members.map((i) => lots[i]);
    const area = mine.reduce((s, l) => s + l.area, 0);
    // Lawn over every lot, striped along each lot's own street; open
    // ground is plain lawn over its triangles, which meet the lots edge
    // to edge (the city cut them from the same shapes).
    const mineSet = new Set(members);
    for (const l of mine) {
      if (l.open) {
        lawnTriangle(l.c[0], l.c[1], l.c[2]);
        continue;
      }
      const [c0, c1, , c3] = l.c;
      const width = dist(c0, c1);
      const depth = dist(c0, c3);
      const u: P = [(c1[0] - c0[0]) / width, (c1[1] - c0[1]) / width];
      const v: P = [(c3[0] - c0[0]) / depth, (c3[1] - c0[1]) / depth];
      const pt = (a: number, d: number): P => [c0[0] + u[0] * a + v[0] * d, c0[1] + u[1] * a + v[1] * d];
      const [lo, hi, near0, far1] = [0, width, 0, depth];
      const nu = Math.max(1, Math.round((hi - lo) / CELL_M));
      const nv = Math.max(1, Math.round((far1 - near0) / CELL_M));
      for (let a = 0; a < nu; a++) {
        for (let d = 0; d < nv; d++) {
          const [a0, a1] = [lo + (a * (hi - lo)) / nu, lo + ((a + 1) * (hi - lo)) / nu];
          const [d0, d1] = [near0 + (d * (far1 - near0)) / nv, near0 + ((d + 1) * (far1 - near0)) / nv];
          upward(b, [at(pt(a0, d0), LAWN_Y), at(pt(a1, d0), LAWN_Y), at(pt(a1, d1), LAWN_Y), at(pt(a0, d1), LAWN_Y)], d % 2 ? GRASS_DARK : GRASS);
        }
      }
    }
    // The heart of the park: a pond or a clearing in the middle of a lot
    // near its middle, as big as fits inside the park with the path and
    // benches round it (never over a neighbour's lot).
    const mid: P = [mine.reduce((s, l) => s + l.centre[0], 0) / mine.length, mine.reduce((s, l) => s + l.centre[1], 0) / mine.length];
    // The lots carry the paths; open ground between them is just lawn and trees.
    const onStreet = mine.filter((l) => !l.open);
    const hubs = onStreet.length ? onStreet : mine;
    const inPark = (q: P) => pieces.inside(q, (i) => mineSet.has(i));
    const pondWant = area >= POND_AREA_M2 ? 3 + Math.sqrt(area) / 12 : 0;
    let spot = heartSpot(hubs.map((l) => l.centre), mid, inPark, pondWant);
    // No room for a pond on the lots: out in the open ground, if there is.
    if (pondWant && !spot?.pond && hubs.length < mine.length) {
      const open = heartSpot(mine.filter((l) => l.open).map((l) => l.centre), mid, inPark, pondWant);
      if (open?.pond) spot = open;
    }
    const pond = spot?.pond ?? false;
    const radius = spot?.radius ?? 0;
    const heart = { centre: spot?.centre ?? mid };
    // Paths: lot to lot through their middles, and in from the street at
    // each end of a run of lots along it (and now and then along a long run).
    const segments: [P, P][] = [];
    // A heart off the lots: a path out to the nearest lot.
    if (spot && onStreet.length && !onStreet.some((l) => l.centre === spot!.centre)) {
      segments.push([spot.centre, onStreet.reduce((n, l) => (dist(l.centre, spot!.centre) < dist(n.centre, spot!.centre) ? l : n)).centre]);
    }
    for (const [i, j] of links) if (!lots[i].open && !lots[j].open) segments.push([lots[i].centre, lots[j].centre]);
    // Lots joined only across open ground: the shortest paths that tie them together.
    for (const [a, q] of bridges(onStreet, links.filter(([i, j]) => !lots[i].open && !lots[j].open).map(([i, j]) => [onStreet.indexOf(lots[i]), onStreet.indexOf(lots[j])]))) {
      segments.push([a.centre, q.centre]);
    }
    for (const l of onStreet) {
      const alongside = mine.filter((o) => o !== l && (near(o.c[0], l.c[1]) || near(o.c[1], l.c[0])));
      const k = Math.round(hash01(l.frontMid[0], l.frontMid[1], 41) * 1000);
      if (alongside.length < 2 || (mine.length > LONG_RUN && k % LONG_RUN === 0)) segments.push([l.frontMid, l.centre]);
    }
    // A pond fills the heart: paths stop at the path round its shore.
    const shore = radius + PATH_HALF_M;
    const drawn = segments.flatMap((seg) => (pond ? outsideCircle(seg, heart.centre, shore) : [seg]));
    for (const [a, q] of drawn) path(a, q);
    if (!spot) {
      // No room for a heart: lawn, paths and trees only.
    } else if (pond) {
      for (let k = 0; k < 16; k++) {
        const [a0, a1] = [(k * Math.PI) / 8, ((k + 1) * Math.PI) / 8];
        const [h0, h1]: [P, P] = [
          [heart.centre[0] + shore * Math.cos(a0), heart.centre[1] + shore * Math.sin(a0)],
          [heart.centre[0] + shore * Math.cos(a1), heart.centre[1] + shore * Math.sin(a1)],
        ];
        path(h0, h1);
        drawn.push([h0, h1]);
      }
      disc(heart.centre, radius, WATER_Y, WATER);
    } else {
      disc(heart.centre, radius, PATH_Y + 0.01, GRAVEL);
    }
    // Benches facing the middle: round the clearing, or on the pond path.
    const benchR = pond ? shore + PATH_HALF_M + 0.5 : radius + 0.4;
    for (const a of !spot ? [] : pond ? [0.4, 2.0, 3.6, 5.2] : [Math.PI / 2, (3 * Math.PI) / 2]) {
      const [cx, cy] = [Math.cos(a), Math.sin(a)];
      bench([heart.centre[0] + benchR * cx, heart.centre[1] + benchR * cy], [-cy, cx]);
    }
    // Trees over the rest, clear of paths, the middle and the street.
    const keepClear = !spot ? 0 : pond ? shore + PATH_HALF_M + 2.5 : radius + 3;
    const inside = (q: P) => pieces.inside(q, (i) => mineSet.has(i));
    /** Plants a tree at `p` if it lands well inside the park, clear of paths and the middle. */
    const plant = (p: P, t: number) => {
      // Its crown stays over the park: the trunk at least this far in.
      if (![[0, 0], [CROWN_IN_M, 0], [-CROWN_IN_M, 0], [0, CROWN_IN_M], [0, -CROWN_IN_M]].every(([dx, dy]) => inside([p[0] + dx, p[1] + dy]))) return;
      if (dist(p, heart.centre) < keepClear) return;
      if (drawn.some(([s, e]) => toSegment(p, s, e) < PATH_HALF_M + 2)) return;
      const [x, y, z] = at(p, 0);
      trees.push([x, z, t / TREE_SHARE, y, PARK_TREE_SIZE * (0.8 + 0.4 * hash01(p[0], p[1], 34))]);
    };
    for (const l of mine) {
      if (l.open) {
        // Open ground: a jittered grid over the whole map, so trees run on
        // evenly across the triangles; each spot belongs to the one it is in.
        const [a, q, c] = [l.c[0], l.c[1], l.c[2]];
        const g = (v: number) => Math.floor(v / TREE_STEP_M);
        for (let gx = g(Math.min(a[0], q[0], c[0])); gx <= g(Math.max(a[0], q[0], c[0])); gx++) {
          for (let gy = g(Math.min(a[1], q[1], c[1])); gy <= g(Math.max(a[1], q[1], c[1])); gy++) {
            const base: P = [(gx + 0.5) * TREE_STEP_M, (gy + 0.5) * TREE_STEP_M];
            if (!inQuad(base, l.c) || claimed.has(`${gx},${gy}`)) continue;
            claimed.add(`${gx},${gy}`);
            const t = hash01(base[0], base[1], 31);
            if (t > TREE_SHARE) continue;
            plant([base[0] + (hash01(base[0], base[1], 32) - 0.5) * 3, base[1] + (hash01(base[0], base[1], 33) - 0.5) * 3], t);
          }
        }
        continue;
      }
      const [c0, c1, , c3] = l.c;
      const width = dist(c0, c1);
      const depth = dist(c0, c3);
      const u: P = [(c1[0] - c0[0]) / width, (c1[1] - c0[1]) / width];
      const v: P = [(c3[0] - c0[0]) / depth, (c3[1] - c0[1]) / depth];
      for (let a = TREE_STEP_M / 2; a < width; a += TREE_STEP_M) {
        for (let d = TREE_STEP_M / 2; d < depth; d += TREE_STEP_M) {
          const base: P = [c0[0] + u[0] * a + v[0] * d, c0[1] + u[1] * a + v[1] * d];
          const t = hash01(base[0], base[1], 31);
          if (t > TREE_SHARE) continue;
          const ta = a + (hash01(base[0], base[1], 32) - 0.5) * 3;
          const td = d + (hash01(base[0], base[1], 33) - 0.5) * 3;
          if (td < 3) continue; // the street side
          // Within the park, though it may stray onto a neighbouring park lot.
          plant([c0[0] + u[0] * ta + v[0] * td, c0[1] + u[1] * ta + v[1] * td], t);
        }
      }
    }
  }
  const lawn = new THREE.Mesh(b.geometry(), new THREE.MeshLambertMaterial({ vertexColors: true }));
  lawn.receiveShadow = true;
  group.add(lawn);
  if (trees.length) group.add(treeMesh(trees));
  return group;
}
