// Parks: lots the player keeps green, and squares of open ground a park
// spreads over off the lots. Park pieces that touch are drawn as one
// park: a continuous lawn, a path network that links every lot and
// enters from the street at the ends of each run of lots, a clearing with
// benches near the middle (a pond ringed by a path in a big park), and
// trees over the rest. Looks only: what a park does (rents, visits,
// upkeep) is in the simulation.
import * as THREE from "three";
import { MeshBuilder, hash01, type V3 } from "./mesh";
import { treeMesh } from "./roads";

/** Floats per park record in `Sim.parks`: four corners, then 0 for a lot or 1 for open ground. */
export const PARK_STRIDE = 9;

const GRASS = new THREE.Color(0x4f8f3a);
const GRASS_DARK = new THREE.Color(0x468434);
const GRAVEL = new THREE.Color(0xc9b994);
const BENCH = new THREE.Color(0x7a5a3c);
const WATER = new THREE.Color(0x4a7fa8);
/** Grass, paths and water sit this far above the ground, metres. */
const LAWN_Y = 0.16;
/** Open ground's lawn sits just below a lot's, where they overlap. */
const OPEN_LAWN_Y = 0.14;
const PATH_Y = 0.2;
const WATER_Y = 0.22;
/** Grass and paths are draped over the ground in pieces about this long, metres. */
const CELL_M = 4;
/** Half the width of a path, metres. */
const PATH_HALF_M = 1.2;
/** Radius of the clearing in a small park, metres. */
const CLEARING_M = 3.5;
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
  c: [P, P, P, P];
  /** Open ground off the lots: no street, so no entrance and no heart. */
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
  const seen = new Array(lots.length).fill(false);
  const out: { members: number[]; links: [number, number][] }[] = [];
  for (let s = 0; s < lots.length; s++) {
    if (seen[s]) continue;
    const members = [s];
    const links: [number, number][] = [];
    seen[s] = true;
    for (;;) {
      let best: [number, number, number] | undefined;
      for (const m of members) {
        for (let o = 0; o < lots.length; o++) {
          if (seen[o] || !touching(lots[m], lots[o])) continue;
          const d = dist(lots[m].centre, lots[o].centre);
          if (!best || d < best[2]) best = [m, o, d];
        }
      }
      if (!best) break;
      seen[best[1]] = true;
      members.push(best[1]);
      links.push([best[0], best[1]]);
    }
    out.push({ members, links });
  }
  return out;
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
    const width = dist(c[0], c[1]);
    const depth = dist(c[0], c[3]);
    if (width < 1 || depth < 1) continue;
    lots.push({
      c,
      open: r[i + 8] === 1,
      centre: [(c[0][0] + c[1][0] + c[2][0] + c[3][0]) / 4, (c[0][1] + c[1][1] + c[2][1] + c[3][1]) / 4],
      frontMid: [(c[0][0] + c[1][0]) / 2, (c[0][1] + c[1][1]) / 2],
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

  for (const { members, links } of parkGroups(lots)) {
    const mine = members.map((i) => lots[i]);
    const area = mine.reduce((s, l) => s + l.area, 0);
    // Lawn over every lot, striped along each lot's own street.
    for (const l of mine) {
      const [c0, c1, , c3] = l.c;
      const width = dist(c0, c1);
      const depth = dist(c0, c3);
      const u: P = [(c1[0] - c0[0]) / width, (c1[1] - c0[1]) / width];
      const v: P = [(c3[0] - c0[0]) / depth, (c3[1] - c0[1]) / depth];
      const pt = (a: number, d: number): P => [c0[0] + u[0] * a + v[0] * d, c0[1] + u[1] * a + v[1] * d];
      const nu = Math.max(1, Math.round(width / CELL_M));
      const nv = Math.max(1, Math.round(depth / CELL_M));
      for (let a = 0; a < nu; a++) {
        for (let d = 0; d < nv; d++) {
          const [a0, a1] = [(a * width) / nu, ((a + 1) * width) / nu];
          const [d0, d1] = [(d * depth) / nv, ((d + 1) * depth) / nv];
          const y = l.open ? OPEN_LAWN_Y : LAWN_Y;
          upward(b, [at(pt(a0, d0), y), at(pt(a1, d0), y), at(pt(a1, d1), y), at(pt(a0, d1), y)], d % 2 ? GRASS_DARK : GRASS);
        }
      }
    }
    // The heart of the park: the middle of the lot nearest its middle.
    const mid: P = [mine.reduce((s, l) => s + l.centre[0], 0) / mine.length, mine.reduce((s, l) => s + l.centre[1], 0) / mine.length];
    // The lots carry the paths; open ground between them is just lawn and trees.
    const onStreet = mine.filter((l) => !l.open);
    const hubs = onStreet.length ? onStreet : mine;
    const heart = hubs.reduce((h, l) => (dist(l.centre, mid) < dist(h.centre, mid) ? l : h));
    const pond = area >= POND_AREA_M2;
    const roomy = Math.min(dist(heart.c[0], heart.c[1]), dist(heart.c[0], heart.c[3])) / 2;
    const radius = pond ? Math.max(4, Math.min(roomy + 3, 3 + Math.sqrt(area) / 12)) : CLEARING_M;
    // Paths: lot to lot through their middles, and in from the street at
    // each end of a run of lots along it (and now and then along a long run).
    const segments: [P, P][] = [];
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
    const clip = ([a, q]: [P, P]): [P, P] | undefined => {
      if (!pond) return [a, q];
      const [da, dq] = [dist(a, heart.centre), dist(q, heart.centre)];
      if (da < shore && dq < shore) return undefined;
      const cut = (inside: P, outside: P): P => {
        const t = (dist(outside, heart.centre) - shore) / Math.max(dist(inside, outside), 1e-3);
        return [outside[0] + (inside[0] - outside[0]) * t, outside[1] + (inside[1] - outside[1]) * t];
      };
      if (da < shore) return [cut(a, q), q];
      if (dq < shore) return [a, cut(q, a)];
      return [a, q];
    };
    const drawn = segments.map(clip).filter((s): s is [P, P] => !!s);
    for (const [a, q] of drawn) path(a, q);
    if (pond) {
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
    for (const a of pond ? [0.4, 2.0, 3.6, 5.2] : [Math.PI / 2, (3 * Math.PI) / 2]) {
      const [cx, cy] = [Math.cos(a), Math.sin(a)];
      bench([heart.centre[0] + benchR * cx, heart.centre[1] + benchR * cy], [-cy, cx]);
    }
    // Trees over the rest, clear of paths, the middle and the street.
    const keepClear = pond ? shore + PATH_HALF_M + 2.5 : radius + 3;
    for (const l of mine) {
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
          if (td < 3 && !l.open) continue; // the street side
          const p: P = [c0[0] + u[0] * ta + v[0] * td, c0[1] + u[1] * ta + v[1] * td];
          // Within the park, though it may stray onto a neighbouring park lot,
          // Its crown stays over the park: the trunk at least this far in.
          const inside = (q: P) => mine.some((o) => inQuad(q, o.c));
          if (![[0, 0], [CROWN_IN_M, 0], [-CROWN_IN_M, 0], [0, CROWN_IN_M], [0, -CROWN_IN_M]].every(([dx, dy]) => inside([p[0] + dx, p[1] + dy]))) continue;
          if (dist(p, heart.centre) < keepClear) continue;
          if (drawn.some(([s, e]) => toSegment(p, s, e) < PATH_HALF_M + 2)) continue;
          const [x, y, z] = at(p, 0);
          trees.push([x, z, t / TREE_SHARE, y, PARK_TREE_SIZE * (0.8 + 0.4 * hash01(p[0], p[1], 34))]);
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
