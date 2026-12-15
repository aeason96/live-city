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
}

type ToScene = (x: number, y: number) => [number, number];

/** Street half-widths including the sidewalk, by kind (see roads.ts). */
const STREET_HALF_M = [3, 6.5, 10.5, 11, 0];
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

/**
 * Heights of the streets: each segment runs straight between its two end
 * nodes' heights. Answers "how high is the street nearest this point".
 */
export class StreetLevels {
  private cells = new Map<number, number[]>();
  private static readonly CELL = 60;

  constructor(
    readonly streets: Uint32Array,
    readonly positions: Float32Array,
    readonly heights: Float32Array,
  ) {
    if (!heights.length) return;
    const C = StreetLevels.CELL;
    for (let i = 0; i < streets.length / 4; i++) {
      if (streets[4 * i + 2] === REMOVED) continue;
      const [a, b] = [streets[4 * i], streets[4 * i + 1]];
      const [ax, ay, bx, by] = [positions[2 * a], positions[2 * a + 1], positions[2 * b], positions[2 * b + 1]];
      for (let cx = Math.floor(Math.min(ax, bx) / C); cx <= Math.floor(Math.max(ax, bx) / C); cx++) {
        for (let cy = Math.floor(Math.min(ay, by) / C); cy <= Math.floor(Math.max(ay, by) / C); cy++) {
          const key = cx * 100003 + cy;
          const list = this.cells.get(key);
          if (list) list.push(i);
          else this.cells.set(key, [i]);
        }
      }
    }
  }

  get flat(): boolean {
    return this.heights.length === 0;
  }

  /**
   * The height of the street nearest (x, y) within `radius` metres, and
   * how far away it is; undefined if there is none.
   */
  nearest(x: number, y: number, radius = 30): { h: number; d: number } | undefined {
    if (this.flat) return undefined;
    const C = StreetLevels.CELL;
    let best: { h: number; d: number } | undefined;
    const r = Math.ceil(radius / C);
    const [cx0, cy0] = [Math.floor(x / C), Math.floor(y / C)];
    for (let cx = cx0 - r; cx <= cx0 + r; cx++) {
      for (let cy = cy0 - r; cy <= cy0 + r; cy++) {
        for (const i of this.cells.get(cx * 100003 + cy) ?? []) {
          const [h, d] = this.along(i, x, y);
          if (d <= radius && (!best || d < best.d)) best = { h, d };
        }
      }
    }
    return best;
  }

  /** Height at the point of street `i` nearest (x, y), and the distance. */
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
      this.cell = cell / 2;
      this.nx = 2 * (snx - 1) + 1;
      this.ny = 2 * (sny - 1) + 1;
      this.natural = new Float32Array(this.nx * this.ny);
      this.depth = new Float32Array(this.nx * this.ny);
      const sample = (f: Float32Array, i: number, j: number) => {
        const [fi, fj] = [i / 2, j / 2];
        const [i0, j0] = [Math.min(Math.floor(fi), snx - 2), Math.min(Math.floor(fj), sny - 2)];
        const [tx, ty] = [fi - i0, fj - j0];
        const at = (a: number, b: number) => f[a + b * snx];
        return (
          (at(i0, j0) * (1 - tx) + at(i0 + 1, j0) * tx) * (1 - ty) +
          (at(i0, j0 + 1) * (1 - tx) + at(i0 + 1, j0 + 1) * tx) * ty
        );
      };
      for (let j = 0; j < this.ny; j++) {
        for (let i = 0; i < this.nx; i++) {
          this.natural[i + j * this.nx] = sample(data.ground, i, j);
          this.depth[i + j * this.nx] = sample(data.water, i, j);
        }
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
    geo.setIndex(this.gridIndex(() => true));
    this.gridGeo = geo;
    for (let j0 = 0; j0 + 1 < this.ny; j0 += TILE) {
      for (let i0 = 0; i0 + 1 < this.nx; i0 += TILE) {
        const [i1, j1] = [Math.min(this.nx - 1, i0 + TILE), Math.min(this.ny - 1, j0 + TILE)];
        const tile = new THREE.BufferGeometry();
        for (const name of ["position", "uv", "color"]) tile.setAttribute(name, geo.getAttribute(name));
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
    return (at(i, j) * (1 - tx) + at(i + 1, j) * tx) * (1 - ty) + (at(i, j + 1) * (1 - tx) + at(i + 1, j + 1) * tx) * ty;
  }

  /**
   * Grades the ground to the streets: within a street's width (and a
   * little beyond) the ground takes the street's height, then blends back
   * to the natural slope over 16 m. Water is left as it is, so bridges
   * stand over it.
   */
  conform(streets: Uint32Array, levels: StreetLevels) {
    if (!this.hilly) return;
    this.h.set(this.natural);
    if (levels.flat) return this.update();
    const weight = new Float32Array(this.h.length);
    const target = new Float32Array(this.h.length);
    const BLEND = 16;
    for (let s = 0; s < streets.length / 4; s++) {
      const kind = streets[4 * s + 2];
      if (kind === REMOVED) continue;
      const inner = STREET_HALF_M[kind] + 3;
      const reach = inner + BLEND;
      const [a, b] = [streets[4 * s], streets[4 * s + 1]];
      const p = levels.positions;
      const [ax, ay, bx, by] = [p[2 * a], p[2 * a + 1], p[2 * b], p[2 * b + 1]];
      const i0 = Math.max(0, Math.floor((Math.min(ax, bx) - reach - this.ox) / this.cell));
      const i1 = Math.min(this.nx - 1, Math.ceil((Math.max(ax, bx) + reach - this.ox) / this.cell));
      const j0 = Math.max(0, Math.floor((Math.min(ay, by) - reach - this.oy) / this.cell));
      const j1 = Math.min(this.ny - 1, Math.ceil((Math.max(ay, by) + reach - this.oy) / this.cell));
      for (let j = j0; j <= j1; j++) {
        for (let i = i0; i <= i1; i++) {
          const v = i + j * this.nx;
          if (this.depth[v] > WET_M) continue;
          const [h, d] = levels.along(s, this.ox + i * this.cell, this.oy + j * this.cell);
          if (d >= reach) continue;
          const t = d <= inner ? 1 : 1 - (d - inner) / BLEND;
          const w = t * t * (3 - 2 * t);
          if (w > weight[v]) {
            weight[v] = w;
            target[v] = h;
          }
        }
      }
    }
    for (let v = 0; v < this.h.length; v++) {
      if (weight[v] > 0) this.h[v] = this.natural[v] + (target[v] - this.natural[v]) * weight[v];
    }
    this.update();
  }

  /** Writes heights and colours into the ground mesh. */
  private update() {
    const geo = this.gridGeo;
    const pos = geo.getAttribute("position") as THREE.BufferAttribute;
    const col = geo.getAttribute("color") as THREE.BufferAttribute;
    const { nx, ny, h, depth } = this;
    let lo = Infinity;
    let hi = -Infinity;
    for (const v of this.natural) {
      lo = Math.min(lo, v);
      hi = Math.max(hi, v);
    }
    const span = Math.max(1, hi - lo);
    const shore = this.shoreLevels();
    const c = new THREE.Color();
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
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
    pos.needsUpdate = true;
    col.needsUpdate = true;
    // Normals over the whole grid, so they match across tile edges.
    geo.computeVertexNormals();
    for (const { mesh, i0, i1, j0, j1 } of this.tiles) {
      const tile = mesh.geometry;
      if (!tile.getAttribute("normal")) tile.setAttribute("normal", geo.getAttribute("normal"));
      let [lo, hi] = [Infinity, -Infinity];
      for (let j = j0; j <= j1; j++) {
        for (let i = i0; i <= i1; i++) {
          lo = Math.min(lo, h[i + j * nx]);
          hi = Math.max(hi, h[i + j * nx]);
        }
      }
      const [ax, az] = [pos.getX(i0 + j0 * nx), pos.getZ(i0 + j0 * nx)];
      const [bx, bz] = [pos.getX(i1 + j1 * nx), pos.getZ(i1 + j1 * nx)];
      tile.boundingBox = new THREE.Box3(
        new THREE.Vector3(Math.min(ax, bx), lo, Math.min(az, bz)),
        new THREE.Vector3(Math.max(ax, bx), hi, Math.max(az, bz)),
      );
      tile.boundingSphere = tile.boundingBox.getBoundingSphere(new THREE.Sphere());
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
