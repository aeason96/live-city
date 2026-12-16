// Parks: lots the player keeps green. Each is drawn as mown grass over the
// whole lot, draped on the ground, a gravel path in from the street to a
// small round clearing with benches, and trees scattered over the rest.
// Neighbouring park lots join into one bigger park. Looks only: what a
// park does (rents, visits, upkeep) is in the simulation.
import * as THREE from "three";
import { MeshBuilder, hash01, type V3 } from "./mesh";
import { treeMesh } from "./roads";

/** Floats per park record in `Sim.parks`: a lot's four corners. */
export const PARK_STRIDE = 8;

const GRASS = new THREE.Color(0x4f8f3a);
const GRASS_DARK = new THREE.Color(0x468434);
const GRAVEL = new THREE.Color(0xc9b994);
const BENCH = new THREE.Color(0x7a5a3c);
/** Grass and paths sit this far above the ground, metres. */
const LAWN_Y = 0.16;
const PATH_Y = 0.2;
/** Grass is draped over the ground in cells about this big, metres. */
const CELL_M = 4;
/** Half the width of the path, and the clearing's radius, metres. */
const PATH_HALF_M = 1.2;
const CLEARING_M = 3.5;
/** Trees are tried on a jittered grid this fine, metres. */
const TREE_STEP_M = 5;
/** Park trees are bigger than street trees: they have room to spread. */
const PARK_TREE_SIZE = 1.35;

/** Adds a flat polygon facing up, whichever way its corners wind. */
function upward(b: MeshBuilder, corners: V3[], color: THREE.Color) {
  const [a, p, q] = corners;
  const ny = (p[2] - a[2]) * (q[0] - a[0]) - (p[0] - a[0]) * (q[2] - a[2]);
  b.poly(ny >= 0 ? corners : [...corners].reverse(), color);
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
  const count = Math.floor(records.length / PARK_STRIDE);
  if (!count) return group;
  const b = new MeshBuilder();
  const trees: [number, number, number, number, number][] = [];
  for (let i = 0; i < count; i++) {
    const r = records.subarray(i * PARK_STRIDE, (i + 1) * PARK_STRIDE);
    const [x0, y0, x1, y1, , , x3, y3] = r;
    const width = Math.hypot(x1 - x0, y1 - y0);
    const depth = Math.hypot(x3 - x0, y3 - y0);
    if (width < 1 || depth < 1) continue;
    const [ux, uy] = [(x1 - x0) / width, (y1 - y0) / width];
    const [vx, vy] = [(x3 - x0) / depth, (y3 - y0) / depth];
    /** A point `u` along the front and `v` back from it, in the scene, at `lift` over the ground. */
    const at = (u: number, v: number, lift: number): V3 => {
      const [sx, sy] = [x0 + ux * u + vx * v, y0 + uy * u + vy * v];
      const [x, z] = toScene(sx, sy);
      return [x, ground(sx, sy) + lift, z];
    };
    // Lawn, draped over the ground cell by cell, in two greens like
    // mowing stripes.
    const nu = Math.max(1, Math.round(width / CELL_M));
    const nv = Math.max(1, Math.round(depth / CELL_M));
    for (let a = 0; a < nu; a++) {
      for (let c = 0; c < nv; c++) {
        const [u0, u1] = [(a * width) / nu, ((a + 1) * width) / nu];
        const [v0, v1] = [(c * depth) / nv, ((c + 1) * depth) / nv];
        upward(b, [at(u0, v0, LAWN_Y), at(u1, v0, LAWN_Y), at(u1, v1, LAWN_Y), at(u0, v1, LAWN_Y)], c % 2 ? GRASS_DARK : GRASS);
      }
    }
    // A path in from the street to a clearing in the middle.
    const mu = width / 2;
    const mv = Math.min(depth / 2, Math.max(CLEARING_M + 2, depth - CLEARING_M - 2));
    const steps = Math.max(1, Math.round(mv / CELL_M));
    for (let s = 0; s < steps; s++) {
      const [v0, v1] = [(s * mv) / steps, ((s + 1) * mv) / steps];
      upward(b, [at(mu - PATH_HALF_M, v0, PATH_Y), at(mu + PATH_HALF_M, v0, PATH_Y), at(mu + PATH_HALF_M, v1, PATH_Y), at(mu - PATH_HALF_M, v1, PATH_Y)], GRAVEL);
    }
    const ring: V3[] = [];
    for (let k = 0; k < 12; k++) {
      const a = (k * Math.PI) / 6;
      ring.push(at(mu + CLEARING_M * Math.cos(a), mv + CLEARING_M * Math.sin(a), PATH_Y));
    }
    upward(b, ring, GRAVEL);
    // Two benches facing each other across the clearing.
    for (const side of [-1, 1]) {
      const v = mv + side * (CLEARING_M + 0.4);
      const [p, q] = [at(mu - 0.9, v, 0), at(mu + 0.9, v, 0)];
      const h = Math.max(p[1], q[1]);
      b.wall(p[0], p[2], q[0], q[2], h, h + 0.45, BENCH);
      b.wall(q[0], q[2], p[0], p[2], h, h + 0.45, BENCH);
    }
    // Trees over the rest, clear of the path, the clearing and the street.
    for (let u = TREE_STEP_M / 2; u < width; u += TREE_STEP_M) {
      for (let v = TREE_STEP_M / 2; v < depth; v += TREE_STEP_M) {
        const t = hash01(x0 + u, y0 + v, 31);
        const tu = u + (hash01(x0 + u, y0 + v, 32) - 0.5) * 3;
        const tv = v + (hash01(x0 + u, y0 + v, 33) - 0.5) * 3;
        if (tu < 1.5 || tu > width - 1.5 || tv < 3 || tv > depth - 1.5) continue;
        if (Math.abs(tu - mu) < PATH_HALF_M + 2.5 && tv < mv) continue;
        if (Math.hypot(tu - mu, tv - mv) < CLEARING_M + 3) continue;
        if (t > 0.75) continue;
        const [x, y, z] = at(tu, tv, 0);
        trees.push([x, z, t / 0.75, y, PARK_TREE_SIZE * (0.8 + 0.4 * hash01(tu, tv, 34))]);
      }
    }
  }
  const lawn = new THREE.Mesh(b.geometry(), new THREE.MeshLambertMaterial({ vertexColors: true }));
  lawn.receiveShadow = true;
  group.add(lawn);
  if (trees.length) group.add(treeMesh(trees));
  return group;
}
