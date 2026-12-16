// A small mesh builder: collects triangles with normals, texture
// coordinates and vertex colours, then makes one BufferGeometry. Used to
// merge many roads, buildings or vehicle parts into a few draw calls.
import * as THREE from "three";

export type V3 = [number, number, number];
export type UV = [number, number];

const NO_UV: UV = [0.5, 0.02];

export class MeshBuilder {
  /** Added to the height of every vertex: where the current piece stands. */
  lift = 0;
  /**
   * Light the pieces added now give off after dark (linear RGB), e.g. a
   * paper lantern or a lit sign; null for none. See `night.ts`.
   */
  glow: V3 | null = null;
  /**
   * The building the pieces added now belong to, for lit windows at
   * night: [share of floor space that is homes, share that is shops, a
   * number in [0, 1) of its own]; null for none.
   */
  win: V3 | null = null;
  private pos: number[] = [];
  private nor: number[] = [];
  private uv: number[] = [];
  private col: number[] = [];
  private idx: number[] = [];
  private glows: number[] = [];
  private wins: number[] = [];
  private anyGlow = false;
  private anyWin = false;

  /** Per-vertex extras for one new vertex. */
  private extras() {
    const g = this.glow;
    const w = this.win;
    if (g) this.anyGlow = true;
    if (w) this.anyWin = true;
    this.glows.push(g?.[0] ?? 0, g?.[1] ?? 0, g?.[2] ?? 0);
    this.wins.push(w?.[0] ?? 0, w?.[1] ?? 0, w?.[2] ?? 0);
  }

  get vertexCount(): number {
    return this.pos.length / 3;
  }

  /**
   * A flat polygon (3 or more corners, convex, in order around it), facing
   * the side its corners wind counter-clockwise around. `uvs` default to a
   * plain spot of any texture.
   */
  poly(corners: V3[], color: THREE.Color, uvs?: UV[]): number {
    const first = this.vertexCount;
    const [a, b, c] = corners;
    const n = normal(a, b, c);
    corners.forEach((p, i) => {
      this.pos.push(p[0], p[1] + this.lift, p[2]);
      this.nor.push(n[0], n[1], n[2]);
      const t = uvs?.[i] ?? NO_UV;
      this.uv.push(t[0], t[1]);
      this.col.push(color.r, color.g, color.b);
      this.extras();
    });
    for (let i = 1; i + 1 < corners.length; i++) this.idx.push(first, first + i, first + i + 1);
    return first;
  }

  /**
   * A vertical wall from (x0, z0) to (x1, z1) between heights y0 and y1,
   * facing along (-dz, dx) of its direction (dx, dz). The texture repeats
   * once per `bay` metres across and once per `storey` metres up, rounded
   * to whole bays so windows are never cut.
   */
  wall(x0: number, z0: number, x1: number, z1: number, y0: number, y1: number, color: THREE.Color, bay = 0, storey = 0) {
    let u = 0;
    let v0 = 0;
    let v1 = 0;
    if (bay > 0 && storey > 0) {
      u = Math.max(1, Math.round(Math.hypot(x1 - x0, z1 - z0) / bay));
      v0 = Math.round(y0 / storey);
      v1 = v0 + Math.max(1, Math.round((y1 - y0) / storey));
    }
    const uvs: UV[] | undefined = bay > 0 ? [[0, v0], [u, v0], [u, v1], [0, v1]] : undefined;
    this.poly([[x0, y0, z0], [x1, y0, z1], [x1, y1, z1], [x0, y1, z0]], color, uvs);
  }

  /**
   * Like `poly`, but turns the polygon to face roughly `toward` (a
   * direction), whichever order the corners were listed in.
   */
  face(corners: V3[], color: THREE.Color, toward: V3): number {
    const n = normal(corners[0], corners[1], corners[2]);
    const dot = n[0] * toward[0] + n[1] * toward[1] + n[2] * toward[2];
    return this.poly(dot < 0 ? [...corners].reverse() : corners, color);
  }

  /** Four walls around an axis-aligned box, without top or bottom. */
  walls(x0: number, z0: number, x1: number, z1: number, y0: number, y1: number, color: THREE.Color, bay = 0, storey = 0) {
    this.wall(x0, z1, x1, z1, y0, y1, color, bay, storey);
    this.wall(x1, z1, x1, z0, y0, y1, color, bay, storey);
    this.wall(x1, z0, x0, z0, y0, y1, color, bay, storey);
    this.wall(x0, z0, x0, z1, y0, y1, color, bay, storey);
  }

  /** A flat horizontal rectangle facing up. */
  top(x0: number, z0: number, x1: number, z1: number, y: number, color: THREE.Color) {
    this.poly([[x0, y, z0], [x0, y, z1], [x1, y, z1], [x1, y, z0]], color);
  }

  /** A closed axis-aligned box (no bottom). */
  box(x0: number, z0: number, x1: number, z1: number, y0: number, y1: number, color: THREE.Color) {
    this.walls(x0, z0, x1, z1, y0, y1, color);
    this.top(x0, z0, x1, z1, y1, color);
  }

  /**
   * A flat strip `width` wide along a segment, at height `y`, facing up.
   * `extend` lengthens it at both ends.
   */
  strip(ax: number, az: number, bx: number, bz: number, width: number, y: number, color: THREE.Color, extend = 0): number {
    const len = Math.hypot(bx - ax, bz - az) || 1;
    const [dx, dz] = [(bx - ax) / len, (bz - az) / len];
    const [nx, nz] = [-dz * (width / 2), dx * (width / 2)];
    const [ex, ez] = [dx * extend, dz * extend];
    return this.poly(
      [
        [ax - ex + nx, y, az - ez + nz],
        [bx + ex + nx, y, bz + ez + nz],
        [bx + ex - nx, y, bz + ez - nz],
        [ax - ex - nx, y, az - ez - nz],
      ],
      color,
    );
  }

  /** A flat disc facing up, `sides` corners. */
  disc(x: number, z: number, r: number, y: number, color: THREE.Color, sides = 16): number {
    const corners: V3[] = [];
    for (let i = 0; i < sides; i++) {
      const a = (-i / sides) * Math.PI * 2;
      corners.push([x + r * Math.cos(a), y, z + r * Math.sin(a)]);
    }
    return this.poly(corners, color);
  }

  /**
   * A flat sheet facing up, `rows` by `cols` quads sharing their corners:
   * `at(r, c)` gives corner (r, c) at height `y`, for r in 0..rows and c
   * in 0..cols, in either order round the sheet. Fine sheets bend over
   * the ground when lifted; see `liftGeometry`.
   */
  sheet(rows: number, cols: number, at: (r: number, c: number) => [number, number], y: number, color: THREE.Color): number {
    const first = this.vertexCount;
    for (let r = 0; r <= rows; r++) {
      for (let c = 0; c <= cols; c++) {
        const [x, z] = at(r, c);
        this.pos.push(x, y + this.lift, z);
        this.nor.push(0, 1, 0);
        this.uv.push(NO_UV[0], NO_UV[1]);
        this.col.push(color.r, color.g, color.b);
        this.extras();
      }
    }
    // Wind the triangles to face up: (row step) x (column step) points
    // down when rows run clockwise of columns seen from above.
    const [p0, pr, pc] = [at(0, 0), at(1, 0), at(0, 1)];
    const up = (pr[1] - p0[1]) * (pc[0] - p0[0]) - (pr[0] - p0[0]) * (pc[1] - p0[1]) > 0;
    const w = cols + 1;
    for (let r = 0; r < rows; r++) {
      for (let c = 0; c < cols; c++) {
        const v = first + r * w + c;
        if (up) this.idx.push(v, v + w, v + 1, v + 1, v + w, v + w + 1);
        else this.idx.push(v, v + 1, v + w, v + 1, v + w + 1, v + w);
      }
    }
    return first;
  }

  geometry(): THREE.BufferGeometry {
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.BufferAttribute(new Float32Array(this.pos), 3));
    geo.setAttribute("normal", new THREE.BufferAttribute(new Float32Array(this.nor), 3));
    geo.setAttribute("uv", new THREE.BufferAttribute(new Float32Array(this.uv), 2));
    geo.setAttribute("color", new THREE.BufferAttribute(new Float32Array(this.col), 3));
    if (this.anyGlow) geo.setAttribute("glow", new THREE.BufferAttribute(new Float32Array(this.glows), 3));
    if (this.anyWin) geo.setAttribute("win", new THREE.BufferAttribute(new Float32Array(this.wins), 3));
    const index = this.vertexCount > 65535 ? new Uint32Array(this.idx) : new Uint16Array(this.idx);
    geo.setIndex(new THREE.BufferAttribute(index, 1));
    geo.computeBoundingSphere();
    return geo;
  }
}

/**
 * Unit normal of the triangle a, b, c (counter-clockwise when seen from
 * the side it faces).
 */
function normal(a: V3, b: V3, c: V3): V3 {
  const [ux, uy, uz] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
  const [vx, vy, vz] = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
  const n: V3 = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
  const len = Math.hypot(n[0], n[1], n[2]) || 1;
  return [n[0] / len, n[1] / len, n[2] / len];
}

/**
 * Raises every vertex of `geo` by `lift(x, z)` at its scene position: drapes
 * flat-built geometry (streets, markings) over the terrain.
 */
export function liftGeometry(geo: THREE.BufferGeometry, lift: (x: number, z: number) => number) {
  const pos = geo.getAttribute("position") as THREE.BufferAttribute;
  for (let v = 0; v < pos.count; v++) pos.setY(v, pos.getY(v) + lift(pos.getX(v), pos.getZ(v)));
  pos.needsUpdate = true;
  geo.computeBoundingSphere();
}

/** A stable pseudo-random number in [0, 1) from a few numbers: for looks only. */
export function hash01(...xs: number[]): number {
  let h = 0x811c9dc5;
  for (const x of xs) {
    h = Math.imul(h ^ (Math.round(x * 16) | 0), 0x01000193);
    h ^= h >>> 15;
    h = Math.imul(h, 0x2c1b3c6d);
    h ^= h >>> 12;
  }
  return (h >>> 0) / 4294967296;
}

/** One of `items`, picked by `t` in [0, 1). */
export function pick<T>(items: T[], t: number): T {
  return items[Math.min(items.length - 1, Math.floor(t * items.length))];
}
