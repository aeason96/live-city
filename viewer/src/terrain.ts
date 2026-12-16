// The land under the city: ground shaded by height and slope, lakes and
// rivers, and the ground graded to the streets (cuttings and embankments).
// Draws the terrain grid the simulation gives it; the simulation decides
// heights, water and where bridges stand (crates/network/src/terrain.rs).
import * as THREE from "three";

/** The simulation's terrain grid: see `Sim::terrain_info` in crates/wasm. */
export interface TerrainData {
  /** [origin_x, origin_y, cell_m, nx, ny] */
  info: Float32Array;
  /** Ground (or bed) height per point, row by row. */
  ground: Float32Array;
  /** Water depth per point; 0 on dry land. */
  water: Float32Array;
  /**
   * The grid is already fine enough to draw (see `Sim::terrain_detail`);
   * otherwise it is drawn on a grid twice as fine.
   */
  detail?: boolean;
}

type ToScene = (x: number, y: number) => [number, number];
/** `[minX, minY, maxX, maxY]`, simulation metres. */
export type Box = [number, number, number, number];
/** Grid points `[i0, i1, j0, j1]`, inclusive. */
type Rect = [number, number, number, number];

/** Rectangles merged until none overlap (or touch), so no point is done twice. */
function mergeRects(rects: Rect[]): Rect[] {
  const out = rects.map((r) => [...r] as Rect);
  for (let merged = true; merged; ) {
    merged = false;
    for (let a = 0; a < out.length && !merged; a++) {
      for (let b = a + 1; b < out.length; b++) {
        const [p, q] = [out[a], out[b]];
        if (p[0] > q[1] + 1 || q[0] > p[1] + 1 || p[2] > q[3] + 1 || q[2] > p[3] + 1) continue;
        out[a] = [Math.min(p[0], q[0]), Math.max(p[1], q[1]), Math.min(p[2], q[2]), Math.max(p[3], q[3])];
        out.splice(b, 1);
        merged = true;
        break;
      }
    }
  }
  return out;
}

/** Street half-widths including the sidewalk, by kind (see roads.ts). */
const STREET_HALF_M = [3, 6.5, 10.5, 11, 0, 2];
const REMOVED = 4;
const WET_M = 0.05;
/** Ground tiles are this many grid cells on a side. */
const TILE = 64;

const GRASS_LOW = new THREE.Color(0x9fb784);
const GRASS_HIGH = new THREE.Color(0x87a56b);
const MEADOW = new THREE.Color(0xb3bd84);
const ROCK = new THREE.Color(0x9c9284);
const SAND = new THREE.Color(0xd9cfa3);
const BED = new THREE.Color(0x8c8466);
const SHALLOW = new THREE.Color(0x6aaec0);
const DEEP = new THREE.Color(0x2f6c93);

/** Junctions are level this far beyond their widest street's sidewalk. */
const JUNCTION_MARGIN_M = 1.5;
/** Over this distance a street eases from a level junction into its grade. */
const JUNCTION_EASE_M = 14;

/**
 * Heights of the streets: each segment runs straight between its two end
 * nodes' heights, except that where three or more streets meet the
 * junction is level, and the streets ease into it. Answers "how high is
 * the street surface at this point", the same for the ground graded under
 * the streets, the street meshes and the traffic on them.
 */
export class StreetLevels {
  private cells = new Map<number, number[]>();
  /** Junction nodes (three or more neighbours) by cell. */
  private junctionCells = new Map<number, number[]>();
  /** Radius of the level area round each junction node; 0 elsewhere. */
  private plateau: Float32Array;
  private static readonly CELL = 60;

  constructor(
    readonly streets: Uint32Array,
    readonly positions: Float32Array,
    readonly heights: Float32Array,
  ) {
    this.plateau = new Float32Array(heights.length);
    if (!heights.length) return;
    const C = StreetLevels.CELL;
    const neighbours = new Map<number, Set<number>>();
    const widest = new Map<number, number>();
    for (let i = 0; i < streets.length / 4; i++) {
      const kind = streets[4 * i + 2];
      if (kind === REMOVED) continue;
      const [a, b] = [streets[4 * i], streets[4 * i + 1]];
      if (a === b) continue;
      for (const [n, m] of [[a, b], [b, a]]) {
        const set = neighbours.get(n) ?? new Set<number>();
        set.add(m);
        neighbours.set(n, set);
        widest.set(n, Math.max(widest.get(n) ?? 0, STREET_HALF_M[kind]));
      }
      const [ax, ay, bx, by] = [positions[2 * a], positions[2 * a + 1], positions[2 * b], positions[2 * b + 1]];
      for (let cx = Math.floor(Math.min(ax, bx) / C); cx <= Math.floor(Math.max(ax, bx) / C); cx++) {
        for (let cy = Math.floor(Math.min(ay, by) / C); cy <= Math.floor(Math.max(ay, by) / C); cy++) {
          push(this.cells, cx * 100003 + cy, i);
        }
      }
    }
    // Nodes in ascending order, so the lists never depend on map order.
    const nodes = [...neighbours.keys()].sort((p, q) => p - q);
    for (const n of nodes) {
      if (neighbours.get(n)!.size < 3) continue;
      this.plateau[n] = widest.get(n)! + JUNCTION_MARGIN_M;
      const reach = this.plateau[n] + JUNCTION_EASE_M;
      const [x, y] = [positions[2 * n], positions[2 * n + 1]];
      for (let cx = Math.floor((x - reach) / C); cx <= Math.floor((x + reach) / C); cx++) {
        for (let cy = Math.floor((y - reach) / C); cy <= Math.floor((y + reach) / C); cy++) {
          push(this.junctionCells, cx * 100003 + cy, n);
        }
      }
    }
  }

  get flat(): boolean {
    return this.heights.length === 0;
  }

  /**
   * The street surface height nearest (x, y) within `radius` metres, and
   * how far away that street's centre line is; undefined if there is none.
   */
  nearest(x: number, y: number, radius = 30): { h: number; d: number } | undefined {
    if (this.flat) return undefined;
    const C = StreetLevels.CELL;
    let best: { h: number; d: number } | undefined;
    const r = Math.ceil(radius / C);
    const [cx0, cy0] = [Math.floor(x / C), Math.floor(y / C)];
    const visit = (cx: number, cy: number) => {
      // Skip cells wholly farther away than the best street so far.
      const gx = Math.max(cx * C - x, 0, x - (cx + 1) * C);
      const gy = Math.max(cy * C - y, 0, y - (cy + 1) * C);
      if (Math.hypot(gx, gy) > (best?.d ?? radius)) return;
      for (const i of this.cells.get(cx * 100003 + cy) ?? []) {
        const [h, d] = this.along(i, x, y);
        if (d <= radius && (!best || d < best.d)) best = { h, d };
      }
    };
    visit(cx0, cy0);
    for (let cx = cx0 - r; cx <= cx0 + r; cx++) {
      for (let cy = cy0 - r; cy <= cy0 + r; cy++) {
        if (cx !== cx0 || cy !== cy0) visit(cx, cy);
      }
    }
    if (best) best.h = this.level(x, y, best.h);
    return best;
  }

  /**
   * Height on the straight grade of street `i` at the point nearest
   * (x, y), and the distance; junctions are not levelled (see `level`).
   */
  along(i: number, x: number, y: number): [number, number] {
    const s = this.streets;
    const p = this.positions;
    const [a, b] = [s[4 * i], s[4 * i + 1]];
    const [ax, ay, bx, by] = [p[2 * a], p[2 * a + 1], p[2 * b], p[2 * b + 1]];
    const [dx, dy] = [bx - ax, by - ay];
    const t = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy || 1)));
    const h = this.heights[a] + (this.heights[b] - this.heights[a]) * t;
    return [h, Math.hypot(x - ax - t * dx, y - ay - t * dy)];
  }

  /**
   * Levels a street height `h` found at (x, y) towards a junction there:
   * all of the junction's height within its level area, easing back to
   * `h` over the next few metres.
   */
  level(x: number, y: number, h: number): number {
    const C = StreetLevels.CELL;
    const list = this.junctionCells.get(Math.floor(x / C) * 100003 + Math.floor(y / C));
    if (!list) return h;
    // Where two junctions' areas overlap, a blend of both keeps the
    // surface continuous.
    let w = 0;
    let sum = 0;
    let sumH = 0;
    for (const n of list) {
      const d = Math.hypot(x - this.positions[2 * n], y - this.positions[2 * n + 1]);
      const t = Math.min(1, 1 - (d - this.plateau[n]) / JUNCTION_EASE_M);
      if (t <= 0) continue;
      const e = t * t * (3 - 2 * t);
      w = Math.max(w, e);
      sum += e;
      sumH += e * this.heights[n];
    }
    if (w <= 0) return h;
    return h + (sumH / sum - h) * w;
  }
}

function push(map: Map<number, number[]>, key: number, value: number) {
  const list = map.get(key);
  if (list) list.push(value);
  else map.set(key, [value]);
}

/**
 * The ground and water meshes. The render grid is twice as fine as the
 * simulation's, so streets can be graded into the slope.
 */
export class Land {
  readonly group = new THREE.Group();
  /**
   * The ground, drawn as square tiles of the grid so that tiles out of
   * view are skipped. The tiles share one set of vertices.
   */
  readonly ground = new THREE.Group();
  /** The whole grid: holds the shared vertices, and normals across tiles. */
  private gridGeo: THREE.BufferGeometry;
  private groundMat = new THREE.MeshLambertMaterial({ vertexColors: true });
  private tiles: { mesh: THREE.Mesh; i0: number; i1: number; j0: number; j1: number }[] = [];
  private water?: THREE.Mesh;
  /** The 100 m grid texture, made the first time it is shown. */
  private grid?: THREE.Texture;
  private ox: number;
  private oy: number;
  private cell: number;
  private nx: number;
  private ny: number;
  /** Natural ground, conformed ground and water depth per render point. */
  private natural: Float32Array;
  private h: Float32Array;
  private depth: Float32Array;
  readonly hilly: boolean;
  /** Height between the lowest and highest natural ground, metres. */
  readonly relief: number;
  /** Lowest natural ground, metres. */
  private lowest: number;
  /** The water level near each point (see `shoreLevels`): fixed, so kept. */
  private shore?: Float32Array;

  constructor(
    data: TerrainData | undefined,
    worldSize: number,
    private toScene: ToScene,
  ) {
    if (data && data.info.length === 5) {
      const [ox, oy, cell, snx, sny] = data.info;
      this.hilly = true;
      this.ox = ox;
      this.oy = oy;
      const k = data.detail ? 1 : 2;
      this.cell = cell / k;
      this.nx = k * (snx - 1) + 1;
      this.ny = k * (sny - 1) + 1;
      this.natural = new Float32Array(this.nx * this.ny);
      this.depth = new Float32Array(this.nx * this.ny);
      const sample = (f: Float32Array, i: number, j: number) => {
        const [fi, fj] = [i / k, j / k];
        const [i0, j0] = [Math.min(Math.floor(fi), snx - 2), Math.min(Math.floor(fj), sny - 2)];
        const [tx, ty] = [fi - i0, fj - j0];
        const at = (a: number, b: number) => f[a + b * snx];
        return (
          (at(i0, j0) * (1 - tx) + at(i0 + 1, j0) * tx) * (1 - ty) +
          (at(i0, j0 + 1) * (1 - tx) + at(i0 + 1, j0 + 1) * tx) * ty
        );
      };
      // The water surface, spread a few grid points onto the dry land
      // round it: interpolated, it stays level up to the shore instead of
      // bulging where wet and dry points are averaged.
      const surface = new Float32Array(snx * sny).fill(NaN);
      for (let v = 0; v < surface.length; v++) if (data.water[v] > WET_M) surface[v] = data.ground[v] + data.water[v];
      spreadMax(surface, snx, sny, 3);
      const wetData = data.water.map((w) => (w > WET_M ? 1 : 0));
      const wet = new Float32Array(this.nx * this.ny);
      const level = new Float32Array(this.nx * this.ny);
      for (let j = 0; j < this.ny; j++) {
        for (let i = 0; i < this.nx; i++) {
          const v = i + j * this.nx;
          this.natural[v] = sample(data.ground, i, j);
          level[v] = sample(surface, i, j);
          wet[v] = sample(wetData, i, j);
        }
      }
      // Steep banks and ridge crests that run across the grid at a slant
      // come out as steps; a light smoothing rounds them off.
      smoothGrid(this.natural, this.nx, this.ny, 2);
      // The shore. The grid only says which points are wet, and a bank
      // jumps from below the water to above it between two points, so a
      // shore drawn where the ground meets the water follows the grid in
      // steps. Instead the shore is where the smoothed share of wet points
      // around crosses one half, a smooth curve that keeps straight shores
      // where they were. The ground is reshaped across it: down through
      // the water level there, blending back to the land and the bed
      // within a few metres either side.
      smoothGrid(wet, this.nx, this.ny, 1);
      const SHORE_DROP_M = 4;
      for (let v = 0; v < level.length; v++) {
        if (Number.isNaN(level[v])) continue;
        const s = wet[v] - 0.5;
        const w = 1 - smooth(0, 0.5, Math.abs(s));
        let g = (level[v] - SHORE_DROP_M * s) * w + this.natural[v] * (1 - w);
        // Strictly below the water inside the shore, above it outside.
        if (s > 0) g = Math.min(g, level[v] - 0.6 * s);
        else g = Math.max(g, level[v] - 0.6 * s);
        this.natural[v] = g;
        this.depth[v] = Math.max(0, level[v] - g);
      }
    } else {
      // Flat land: a coarse grid is enough.
      this.hilly = false;
      this.ox = this.oy = -1000;
      this.cell = 100;
      this.nx = this.ny = Math.round((worldSize + 2000) / 100) + 1;
      this.natural = new Float32Array(this.nx * this.ny);
      this.depth = new Float32Array(this.nx * this.ny);
    }
    this.h = this.natural.slice();
    let [lo, hi] = [Infinity, -Infinity];
    for (const v of this.natural) {
      lo = Math.min(lo, v);
      hi = Math.max(hi, v);
    }
    this.relief = this.natural.length ? hi - lo : 0;
    this.lowest = lo;

    // Ground: one vertex per render point, uv in 100 m units for the grid.
    const n = this.nx * this.ny;
    const pos = new Float32Array(n * 3);
    const uv = new Float32Array(n * 2);
    for (let j = 0; j < this.ny; j++) {
      for (let i = 0; i < this.nx; i++) {
        const v = i + j * this.nx;
        const [x, y] = [this.ox + i * this.cell, this.oy + j * this.cell];
        const [sx, sz] = toScene(x, y);
        pos[3 * v] = sx;
        pos[3 * v + 2] = sz;
        uv[2 * v] = x / 100;
        uv[2 * v + 1] = y / 100;
      }
    }
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    geo.setAttribute("uv", new THREE.BufferAttribute(uv, 2));
    geo.setAttribute("color", new THREE.BufferAttribute(new Float32Array(n * 3), 3));
    geo.setAttribute("normal", new THREE.BufferAttribute(new Float32Array(n * 3), 3));
    geo.setIndex(this.gridIndex(() => true));
    this.gridGeo = geo;
    for (let j0 = 0; j0 + 1 < this.ny; j0 += TILE) {
      for (let i0 = 0; i0 + 1 < this.nx; i0 += TILE) {
        const [i1, j1] = [Math.min(this.nx - 1, i0 + TILE), Math.min(this.ny - 1, j0 + TILE)];
        const tile = new THREE.BufferGeometry();
        for (const name of ["position", "uv", "color", "normal"]) tile.setAttribute(name, geo.getAttribute(name));
        tile.setIndex(this.gridIndex(() => true, i0, i1, j0, j1));
        const mesh = new THREE.Mesh(tile, this.groundMat);
        mesh.receiveShadow = true;
        this.tiles.push({ mesh, i0, i1, j0, j1 });
        this.ground.add(mesh);
      }
    }
    this.group.add(this.ground);
    this.update();

    if (this.hilly && this.depth.some((d) => d > WET_M)) {
      this.water = this.waterMesh();
      this.group.add(this.water);
    }
  }

  /** Shows or hides the faint 100 m grid on the ground (off unless drawing roads). */
  showGrid(on: boolean) {
    const mat = this.groundMat;
    if (on && !this.grid) this.grid = gridTexture();
    const map = on ? this.grid! : null;
    if (mat.map === map) return;
    mat.map = map;
    mat.needsUpdate = true;
  }

  /** Ground height at (x, y) in simulation metres, as drawn. */
  height(x: number, y: number): number {
    if (!this.hilly) return 0;
    const fx = Math.max(0, Math.min(this.nx - 1, (x - this.ox) / this.cell));
    const fy = Math.max(0, Math.min(this.ny - 1, (y - this.oy) / this.cell));
    const [i, j] = [Math.min(Math.floor(fx), this.nx - 2), Math.min(Math.floor(fy), this.ny - 2)];
    const [tx, ty] = [fx - i, fy - j];
    const h = this.h;
    const at = (a: number, b: number) => h[a + b * this.nx];
    // On the drawn triangles (see `gridIndex`: split along the diagonal
    // from (i + 1, j) to (i, j + 1)), so that what stands on the ground
    // meets it exactly.
    if (tx + ty <= 1) return at(i, j) + (at(i + 1, j) - at(i, j)) * tx + (at(i, j + 1) - at(i, j)) * ty;
    return at(i + 1, j + 1) + (at(i, j + 1) - at(i + 1, j + 1)) * (1 - tx) + (at(i + 1, j) - at(i + 1, j + 1)) * (1 - ty);
  }

  /**
   * Grades the ground to the streets: within a street's width and one
   * grid cell beyond, the ground takes the street's height (level at
   * junctions, see `StreetLevels`), then blends back to the natural slope
   * over 16 m. The extra cell keeps every ground triangle under a street
   * graded, so none tilts up through it. Water is left as it is, so
   * bridges stand over it.
   */
  conform(streets: Uint32Array, levels: StreetLevels, changed?: Box[]) {
    if (!this.hilly) return;
    // Only the ground near changed streets, when the caller knows where.
    const rects: Rect[] = changed
      ? mergeRects(changed.map((b) => this.rectOf(b)).filter((r): r is Rect => r !== undefined))
      : [[0, this.nx - 1, 0, this.ny - 1]];
    for (const r of rects) this.conformIn(streets, levels, r);
    for (const r of rects) this.update(r);
  }

  /** Grid points `[i0, i1, j0, j1]` within a box in simulation metres, if any. */
  private rectOf([x0, y0, x1, y1]: Box): Rect | undefined {
    const i0 = Math.max(0, Math.floor((x0 - this.ox) / this.cell));
    const i1 = Math.min(this.nx - 1, Math.ceil((x1 - this.ox) / this.cell));
    const j0 = Math.max(0, Math.floor((y0 - this.oy) / this.cell));
    const j1 = Math.min(this.ny - 1, Math.ceil((y1 - this.oy) / this.cell));
    return i0 <= i1 && j0 <= j1 ? [i0, i1, j0, j1] : undefined;
  }

  /** `conform` for the grid points in one rectangle. */
  private conformIn(streets: Uint32Array, levels: StreetLevels, [ri0, ri1, rj0, rj1]: Rect) {
    const { nx } = this;
    for (let j = rj0; j <= rj1; j++) {
      for (let i = ri0; i <= ri1; i++) this.h[i + j * nx] = this.natural[i + j * nx];
    }
    if (levels.flat) return;
    const w = ri1 - ri0 + 1;
    const at = (i: number, j: number) => i - ri0 + (j - rj0) * w;
    const weight = new Float32Array(w * (rj1 - rj0 + 1));
    const dist = new Float32Array(weight.length).fill(Infinity);
    const target = new Float32Array(weight.length);
    const BLEND = 16;
    for (let s = 0; s < streets.length / 4; s++) {
      const kind = streets[4 * s + 2];
      if (kind === REMOVED) continue;
      const inner = STREET_HALF_M[kind] + Math.max(3, this.cell);
      const reach = inner + BLEND;
      const [a, b] = [streets[4 * s], streets[4 * s + 1]];
      const p = levels.positions;
      const [ax, ay, bx, by] = [p[2 * a], p[2 * a + 1], p[2 * b], p[2 * b + 1]];
      const i0 = Math.max(ri0, Math.floor((Math.min(ax, bx) - reach - this.ox) / this.cell));
      const i1 = Math.min(ri1, Math.ceil((Math.max(ax, bx) + reach - this.ox) / this.cell));
      const j0 = Math.max(rj0, Math.floor((Math.min(ay, by) - reach - this.oy) / this.cell));
      const j1 = Math.min(rj1, Math.ceil((Math.max(ay, by) + reach - this.oy) / this.cell));
      for (let j = j0; j <= j1; j++) {
        for (let i = i0; i <= i1; i++) {
          if (this.depth[i + j * nx] > WET_M) continue;
          const v = at(i, j);
          const [h, d] = levels.along(s, this.ox + i * this.cell, this.oy + j * this.cell);
          if (d >= reach) continue;
          const t = d <= inner ? 1 : 1 - (d - inner) / BLEND;
          const wt = t * t * (3 - 2 * t);
          // The most fully graded street wins; among streets that grade a
          // point fully, the nearest, as `StreetLevels.nearest` picks.
          if (wt > weight[v] || (wt === weight[v] && d < dist[v])) {
            weight[v] = wt;
            dist[v] = d;
            target[v] = h;
          }
        }
      }
    }
    for (let j = rj0; j <= rj1; j++) {
      for (let i = ri0; i <= ri1; i++) {
        const v = at(i, j);
        if (weight[v] <= 0) continue;
        const g = i + j * nx;
        const h = levels.level(this.ox + i * this.cell, this.oy + j * this.cell, target[v]);
        this.h[g] = this.natural[g] + (h - this.natural[g]) * weight[v];
      }
    }
  }

  /**
   * Writes heights, colours and normals into the ground mesh for the grid
   * points in `rect` (all of them by default), and uploads only those rows.
   */
  private update([ri0, ri1, rj0, rj1]: Rect = [0, this.nx - 1, 0, this.ny - 1]) {
    const geo = this.gridGeo;
    const pos = geo.getAttribute("position") as THREE.BufferAttribute;
    const col = geo.getAttribute("color") as THREE.BufferAttribute;
    const nrm = geo.getAttribute("normal") as THREE.BufferAttribute;
    const { nx, ny, h, depth } = this;
    // Colours and normals depend on the neighbours' heights too.
    const [i0, i1, j0, j1] = [Math.max(0, ri0 - 1), Math.min(nx - 1, ri1 + 1), Math.max(0, rj0 - 1), Math.min(ny - 1, rj1 + 1)];
    const span = Math.max(1, this.relief);
    const lo = this.lowest;
    const shore = (this.shore ??= this.shoreLevels());
    const c = new THREE.Color();
    for (let j = j0; j <= j1; j++) {
      for (let i = i0; i <= i1; i++) {
        const v = i + j * nx;
        pos.setY(v, h[v]);
        if (!this.hilly) {
          col.setXYZ(v, GRASS_LOW.r, GRASS_LOW.g, GRASS_LOW.b);
          continue;
        }
        const at = (a: number, b: number) => h[Math.max(0, Math.min(nx - 1, a)) + Math.max(0, Math.min(ny - 1, b)) * nx];
        const gx = (at(i + 1, j) - at(i - 1, j)) / (2 * this.cell);
        const gy = (at(i, j + 1) - at(i, j - 1)) / (2 * this.cell);
        const slope = Math.hypot(gx, gy);
        // Hill shading, as on a relief map: light from the north-west,
        // slopes exaggerated so gentle hills still read from above.
        const [ex, ey] = [-4 * gx, -4 * gy];
        const lit = (ex * -0.5 + ey * 0.5 + 0.7) / Math.hypot(ex, ey, 1) / Math.hypot(0.5, 0.5, 0.7);
        const shade = Math.max(0.72, Math.min(1.12, 1 + 0.9 * (lit - 0.7 / Math.hypot(0.5, 0.5, 0.7))));
        if (depth[v] > WET_M) {
          c.copy(BED).multiplyScalar(Math.max(0.5, 1 - depth[v] / 12));
        } else {
          const k = (h[v] - lo) / span;
          c.copy(GRASS_LOW).lerp(GRASS_HIGH, Math.min(1, k * 1.4));
          // Flat valley floors are lusher, high ground drier.
          if (k > 0.7) c.lerp(MEADOW, (k - 0.7) * 1.5);
          c.lerp(ROCK, smooth(0.22, 0.45, slope));
          // A beach: ground less than a metre or two above nearby water.
          if (!Number.isNaN(shore[v])) c.lerp(SAND, 0.8 * (1 - smooth(0.3, 2.0, h[v] - shore[v])));
        }
        if (depth[v] <= WET_M) c.multiplyScalar(shade);
        col.setXYZ(v, c.r, c.g, c.b);
      }
    }
    this.normals(i0, i1, j0, j1);
    // Upload only the rows that changed.
    for (const attr of [pos, col, nrm]) {
      attr.clearUpdateRanges();
      attr.addUpdateRange(j0 * nx * 3, (j1 - j0 + 1) * nx * 3);
      attr.needsUpdate = true;
    }
    for (const { mesh, i0: ti0, i1: ti1, j0: tj0, j1: tj1 } of this.tiles) {
      if (ti1 < i0 || ti0 > i1 || tj1 < j0 || tj0 > j1) continue;
      const tile = mesh.geometry;
      let [lo, hi] = [Infinity, -Infinity];
      for (let j = tj0; j <= tj1; j++) {
        for (let i = ti0; i <= ti1; i++) {
          lo = Math.min(lo, h[i + j * nx]);
          hi = Math.max(hi, h[i + j * nx]);
        }
      }
      const [ax, az] = [pos.getX(ti0 + tj0 * nx), pos.getZ(ti0 + tj0 * nx)];
      const [bx, bz] = [pos.getX(ti1 + tj1 * nx), pos.getZ(ti1 + tj1 * nx)];
      tile.boundingBox = new THREE.Box3(
        new THREE.Vector3(Math.min(ax, bx), lo, Math.min(az, bz)),
        new THREE.Vector3(Math.max(ax, bx), hi, Math.max(az, bz)),
      );
      tile.boundingSphere = tile.boundingBox.getBoundingSphere(new THREE.Sphere());
    }
  }

  /**
   * Vertex normals of the grid points in `[i0, i1] x [j0, j1]`: the sum of
   * the faces around each (as `computeVertexNormals` does, so edited and
   * untouched ground shade alike), normalised.
   */
  private normals(i0: number, i1: number, j0: number, j1: number) {
    const { nx, ny } = this;
    const p = (this.gridGeo.getAttribute("position") as THREE.BufferAttribute).array as Float32Array;
    const nrm = this.gridGeo.getAttribute("normal") as THREE.BufferAttribute;
    const n = nrm.array as Float32Array;
    for (let j = j0; j <= j1; j++) n.fill(0, 3 * (i0 + j * nx), 3 * (i1 + 1 + j * nx));
    const inside = (v: number) => {
      const [i, j] = [v % nx, Math.floor(v / nx)];
      return i >= i0 && i <= i1 && j >= j0 && j <= j1;
    };
    const face = (a: number, b: number, c: number) => {
      // (c - b) x (a - b), as three.js computes it.
      const [bx, by, bz] = [p[3 * b], p[3 * b + 1], p[3 * b + 2]];
      const [cx, cy, cz] = [p[3 * c] - bx, p[3 * c + 1] - by, p[3 * c + 2] - bz];
      const [ax, ay, az] = [p[3 * a] - bx, p[3 * a + 1] - by, p[3 * a + 2] - bz];
      const [fx, fy, fz] = [cy * az - cz * ay, cz * ax - cx * az, cx * ay - cy * ax];
      for (const v of [a, b, c]) {
        if (!inside(v)) continue;
        n[3 * v] += fx;
        n[3 * v + 1] += fy;
        n[3 * v + 2] += fz;
      }
    };
    // Every cell touching the rectangle (see `gridIndex` for the winding).
    for (let j = Math.max(0, j0 - 1); j <= Math.min(ny - 2, j1); j++) {
      for (let i = Math.max(0, i0 - 1); i <= Math.min(nx - 2, i1); i++) {
        const a = i + j * nx;
        const [b, c, d] = [a + 1, a + nx, a + nx + 1];
        face(a, b, c);
        face(b, d, c);
      }
    }
    for (let j = j0; j <= j1; j++) {
      for (let i = i0; i <= i1; i++) {
        const v = 3 * (i + j * nx);
        const len = Math.hypot(n[v], n[v + 1], n[v + 2]) || 1;
        n[v] /= len;
        n[v + 1] /= len;
        n[v + 2] /= len;
      }
    }
  }

  /**
   * The water surface near each dry point, within 50 m, or NaN: spreads
   * the surface out from the water's edge a few points at a time.
   */
  private shoreLevels(): Float32Array {
    const { nx, ny, depth, natural } = this;
    let level = new Float32Array(nx * ny).fill(NaN);
    for (let v = 0; v < level.length; v++) if (depth[v] > WET_M) level[v] = natural[v] + depth[v];
    for (let pass = 0; pass < 4; pass++) {
      const next = level.slice();
      for (let j = 0; j < ny; j++) {
        for (let i = 0; i < nx; i++) {
          const v = i + j * nx;
          if (!Number.isNaN(level[v])) continue;
          for (const w of [i > 0 ? v - 1 : -1, i + 1 < nx ? v + 1 : -1, j > 0 ? v - nx : -1, j + 1 < ny ? v + nx : -1]) {
            if (w >= 0 && !Number.isNaN(level[w])) next[v] = Number.isNaN(next[v]) ? level[w] : Math.max(next[v], level[w]);
          }
        }
      }
      level = next;
    }
    return level;
  }

  /**
   * Water: a surface at the water level, spread a few points beyond the
   * water's edge so that it runs under the bank. The shoreline is then
   * where the ground rises through the surface, not a grid line.
   */
  private waterMesh(): THREE.Mesh {
    const { nx, ny, depth, natural } = this;
    const level = this.shoreLevels();
    const n = nx * ny;
    const pos = new Float32Array(n * 3);
    const col = new Float32Array(n * 3);
    const c = new THREE.Color();
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        const v = i + j * nx;
        const [sx, sz] = this.toScene(this.ox + i * this.cell, this.oy + j * this.cell);
        // A hand's breadth under the level, so wet sand shows at the edge.
        const y = Number.isNaN(level[v]) ? natural[v] - 1 : level[v] - 0.2;
        pos.set([sx, y, sz], 3 * v);
        c.copy(SHALLOW).lerp(DEEP, Math.min(1, depth[v] / 6));
        col.set([c.r, c.g, c.b], 3 * v);
      }
    }
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    geo.setAttribute("color", new THREE.BufferAttribute(col, 3));
    const has = (v: number) => !Number.isNaN(level[v]);
    const shows = (v: number) => level[v] > natural[v];
    geo.setIndex(this.gridIndex((a, b, c2, d) => has(a) && has(b) && has(c2) && has(d) && (shows(a) || shows(b) || shows(c2) || shows(d))));
    geo.computeVertexNormals();
    const mat = new THREE.MeshPhongMaterial({
      vertexColors: true,
      transparent: true,
      opacity: 0.88,
      shininess: 90,
      specular: 0x99bbcc,
    });
    const mesh = new THREE.Mesh(geo, mat);
    mesh.receiveShadow = true;
    return mesh;
  }

  /**
   * Two triangles per grid cell whose corners pass `keep`, for the cells
   * between points (i0, j0) and (i1, j1), by default the whole grid.
   */
  private gridIndex(
    keep: (a: number, b: number, c: number, d: number) => boolean,
    i0 = 0,
    i1 = this.nx - 1,
    j0 = 0,
    j1 = this.ny - 1,
  ): THREE.BufferAttribute {
    const idx: number[] = [];
    const { nx, ny } = this;
    for (let j = j0; j < j1; j++) {
      for (let i = i0; i < i1; i++) {
        const a = i + j * nx;
        const [b, c, d] = [a + 1, a + nx, a + nx + 1];
        if (!keep(a, b, c, d)) continue;
        // Scene z is minus simulation y: this winding faces up.
        idx.push(a, b, c, b, d, c);
      }
    }
    return new THREE.BufferAttribute(nx * ny > 65535 ? new Uint32Array(idx) : new Uint16Array(idx), 1);
  }

  dispose() {
    this.gridGeo.dispose();
    this.group.traverse((o) => {
      if (o instanceof THREE.Mesh) {
        o.geometry.dispose();
        (o.material as THREE.Material).dispose();
      }
    });
    this.grid?.dispose();
  }
}

/**
 * Spreads the defined (non-NaN) values of an nx by ny grid `passes` points
 * onto undefined neighbours, taking the highest neighbour.
 */
function spreadMax(f: Float32Array, nx: number, ny: number, passes: number) {
  for (let pass = 0; pass < passes; pass++) {
    const prev = f.slice();
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        const v = i + j * nx;
        if (!Number.isNaN(prev[v])) continue;
        let best = NaN;
        for (let dj = -1; dj <= 1; dj++) {
          for (let di = -1; di <= 1; di++) {
            const [a, b] = [i + di, j + dj];
            if (a < 0 || b < 0 || a >= nx || b >= ny) continue;
            const w = prev[a + b * nx];
            if (!Number.isNaN(w) && !(w <= best)) best = w;
          }
        }
        f[v] = best;
      }
    }
  }
}

/** Blurs an nx by ny grid in place: `passes` of a 1-4-6-4-1 filter each way. */
function smoothGrid(f: Float32Array, nx: number, ny: number, passes: number) {
  const K = [1 / 16, 4 / 16, 6 / 16, 4 / 16, 1 / 16];
  const tmp = new Float32Array(f.length);
  for (let pass = 0; pass < passes; pass++) {
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        let sum = 0;
        for (let k = -2; k <= 2; k++) sum += K[k + 2] * f[Math.max(0, Math.min(nx - 1, i + k)) + j * nx];
        tmp[i + j * nx] = sum;
      }
    }
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        let sum = 0;
        for (let k = -2; k <= 2; k++) sum += K[k + 2] * tmp[i + Math.max(0, Math.min(ny - 1, j + k)) * nx];
        f[i + j * nx] = sum;
      }
    }
  }
}

function smooth(a: number, b: number, x: number): number {
  const t = Math.max(0, Math.min(1, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
}

/** A faint 100 m grid line, for judging distances while drawing. */
function gridTexture(): THREE.Texture {
  const S = 64;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = S;
  const g = canvas.getContext("2d")!;
  g.fillStyle = "#ffffff";
  g.fillRect(0, 0, S, S);
  g.fillStyle = "#e9ede4";
  g.fillRect(0, 0, S, 1);
  g.fillRect(0, 0, 1, S);
  const tex = new THREE.CanvasTexture(canvas);
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.anisotropy = 8;
  tex.colorSpace = THREE.SRGBColorSpace;
  return tex;
}
