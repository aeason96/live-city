// Three.js scene: ground, streets, transit lines and buildings. Draws state
// it is given; contains no simulation rules.
import * as THREE from "three";
import { MapControls } from "three/examples/jsm/controls/MapControls.js";
import type { Line } from "./protocol";

const STRIDE = 9; // floats per building record
const STOREY_M = 3.2;

// Street kinds from crates/wasm: car-free, local, avenue, expressway, removed.
const STREET_WIDTH = [4, 8, 14, 20, 0];
const STREET_COLOR = [0xd9cfb8, 0x8a8f94, 0x6c7176, 0x4f5459, 0xa9bf8f].map((c) => new THREE.Color(c));

// Housing, retail, office, workshop, civic.
const USE_COLOR = [0xe8d2a6, 0xe07a4f, 0x6f8fc9, 0x9a8f80, 0x7fb07a].map((c) => new THREE.Color(c));

/** Converts simulation metres (x east, y north) to scene coordinates. */
function toScene(x: number, y: number, centre: THREE.Vector2): [number, number] {
  return [x - centre.x, -(y - centre.y)];
}

export class CityScene {
  readonly renderer: THREE.WebGLRenderer;
  readonly scene = new THREE.Scene();
  readonly camera: THREE.PerspectiveCamera;
  readonly controls: MapControls;
  private centre = new THREE.Vector2();
  private positions?: Float32Array;
  private volume?: Uint32Array;
  private ground?: THREE.Mesh;
  private streets?: THREE.Mesh;
  private streetRecords?: Uint32Array;
  private buildings?: THREE.InstancedMesh;
  private grid?: THREE.GridHelper;
  private sun: THREE.DirectionalLight;
  private lines = new THREE.Group();
  private preview = new THREE.Group();
  private cars = movers(20000, [14, 5, 6], 0xf4f1ea);
  private transit = movers(400, [34, 6, 7], 0xffffff);

  constructor(canvas: HTMLCanvasElement) {
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, preserveDrawingBuffer: true });
    this.renderer.setPixelRatio(window.devicePixelRatio);
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFShadowMap;
    this.scene.background = new THREE.Color(0xcfd8dc);
    this.scene.fog = new THREE.Fog(0xcfd8dc, 6000, 14000);

    this.camera = new THREE.PerspectiveCamera(45, 1, 10, 30000);
    this.camera.position.set(700, 1100, 1500);
    this.controls = new MapControls(this.camera, canvas);
    this.controls.maxPolarAngle = Math.PI * 0.45;
    this.controls.minDistance = 100;
    this.controls.maxDistance = 12000;
    this.controls.enableDamping = true;
    this.controls.screenSpacePanning = false; // pan along the ground
    this.setBuilding(false);

    this.scene.add(new THREE.HemisphereLight(0xffffff, 0x8d8a7a, 1.6));
    const sun = (this.sun = new THREE.DirectionalLight(0xfff4e0, 2.2));
    sun.position.set(-1500, 3000, 1200);
    sun.castShadow = true;
    sun.shadow.mapSize.set(4096, 4096);
    const s = sun.shadow.camera;
    s.left = s.bottom = -2600;
    s.right = s.top = 2600;
    s.far = 8000;
    this.scene.add(sun);

    this.scene.add(this.cars, this.transit, this.lines, this.preview);

    window.addEventListener("resize", () => this.resize());
    this.resize();
    this.renderer.setAnimationLoop(() => {
      this.controls.update();
      this.renderer.render(this.scene, this.camera);
    });
  }

  /**
   * Mouse buttons: right-drag always pans and middle-drag turns. Left-drag
   * also pans while just looking, and is free for clicks while building.
   */
  setBuilding(building: boolean) {
    this.controls.mouseButtons = {
      LEFT: building ? null : THREE.MOUSE.PAN,
      MIDDLE: THREE.MOUSE.ROTATE,
      RIGHT: THREE.MOUSE.PAN,
    };
  }

  /**
   * Moves the view from held keys: `forward`/`right` in -1..1 slide over
   * the ground, `turn` in -1..1 orbits, `zoom` in -1..1 moves closer or
   * further. Speed scales with height so it feels the same at any zoom.
   */
  nudge(dt: number, forward: number, right: number, turn: number, zoom: number) {
    const cam = this.camera.position;
    const target = this.controls.target;
    const offset = cam.clone().sub(target);
    if (forward || right) {
      const ahead = new THREE.Vector3(-offset.x, 0, -offset.z).normalize();
      const side = new THREE.Vector3(-ahead.z, 0, ahead.x);
      const speed = Math.max(150, offset.length()) * 0.5 * dt;
      const move = ahead.multiplyScalar(forward * speed).add(side.multiplyScalar(right * speed));
      cam.add(move);
      target.add(move);
    }
    if (turn) {
      offset.applyAxisAngle(new THREE.Vector3(0, 1, 0), turn * 1.6 * dt);
      cam.copy(target).add(offset);
    }
    if (zoom) {
      const len = THREE.MathUtils.clamp(
        offset.length() * Math.exp(-zoom * 1.5 * dt),
        this.controls.minDistance,
        this.controls.maxDistance,
      );
      cam.copy(target).add(offset.setLength(len));
    }
  }

  resize() {
    const { innerWidth: w, innerHeight: h } = window;
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
  }

  /** Sets up the ground for a square world of `size` metres. */
  setWorld(size: number) {
    this.centre.set(size / 2, size / 2);
    if (this.ground) {
      this.scene.remove(this.ground, this.grid!);
      this.ground.geometry.dispose();
    }
    const side = size + 2000;
    this.ground = new THREE.Mesh(
      new THREE.PlaneGeometry(side, side),
      new THREE.MeshLambertMaterial({ color: 0xa9bf8f }),
    );
    this.ground.rotation.x = -Math.PI / 2;
    this.ground.receiveShadow = true;
    // Faint 100 m grid, for judging distances while drawing.
    const cells = Math.round(side / 100);
    this.grid = new THREE.GridHelper(cells * 100, cells, 0x8fa676, 0x9db384);
    this.grid.position.y = 0.05;
    this.scene.add(this.ground, this.grid);
    const sc = this.sun.shadow.camera;
    sc.left = sc.bottom = -size / 2 - 300;
    sc.right = sc.top = size / 2 + 300;
    sc.updateProjectionMatrix();
    const d = Math.min(size, 4000);
    this.camera.position.set(-0.2 * d, 0.55 * d, 0.75 * d);
    this.controls.target.set(0, 0, 0);
    this.setBuildings(new Float32Array());
    this.setMovers(new Float32Array(), new Float32Array());
  }

  /** Redraws streets and transit lines, e.g. after an edit. */
  setNetwork(positions: Float32Array, streets: Uint32Array, lines: Line[]) {
    this.positions = positions;
    this.setStreets(streets);
    const pos = (n: number) => toScene(positions[2 * n], positions[2 * n + 1], this.centre);
    clearGroup(this.lines);
    // Each frequency line is one route per direction: draw each name once.
    const seen = new Set<string>();
    const stopGeo = new THREE.CylinderGeometry(9, 9, 2, 16);
    for (const line of lines) {
      if (seen.has(line.name)) continue;
      seen.add(line.name);
      const n = line.nodes.length;
      const color = lineColor(line.name, line.vehicle);
      const geo = ribbons(n - 1, (i) => {
        const [ax, az] = pos(line.nodes[i]);
        const [bx, bz] = pos(line.nodes[i + 1]);
        return { ax, az, bx, bz, width: 5, y: 0.6 };
      });
      const mat = new THREE.MeshLambertMaterial({ color });
      this.lines.add(new THREE.Mesh(geo, mat));
      for (const node of line.nodes) {
        const stop = new THREE.Mesh(stopGeo, mat);
        const [x, z] = pos(node);
        stop.position.set(x, 1, z);
        this.lines.add(stop);
      }
    }
  }

  /** Where a screen point hits the ground, in simulation metres. */
  groundPoint(clientX: number, clientY: number): [number, number] | undefined {
    if (!this.ground) return undefined;
    const ndc = new THREE.Vector2((clientX / window.innerWidth) * 2 - 1, -(clientY / window.innerHeight) * 2 + 1);
    const ray = new THREE.Raycaster();
    ray.setFromCamera(ndc, this.camera);
    const hit = ray.intersectObject(this.ground)[0];
    if (!hit) return undefined;
    return [hit.point.x + this.centre.x, -hit.point.z + this.centre.y];
  }

  /**
   * Shows a drawing in progress: a polyline through `points` (metres) and
   * a dot on each of `dots`.
   */
  setPreview(points: [number, number][], dots: [number, number][], color: number, width: number) {
    clearGroup(this.preview);
    const mat = new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 0.75, depthTest: false });
    if (points.length >= 2) {
      const geo = ribbons(points.length - 1, (i) => {
        const [ax, az] = toScene(points[i][0], points[i][1], this.centre);
        const [bx, bz] = toScene(points[i + 1][0], points[i + 1][1], this.centre);
        return { ax, az, bx, bz, width, y: 1.5 };
      });
      this.preview.add(new THREE.Mesh(geo, mat));
    }
    const dotGeo = new THREE.CylinderGeometry(Math.max(8, width), Math.max(8, width), 3, 20);
    for (const [x, y] of dots) {
      const dot = new THREE.Mesh(dotGeo, mat);
      const [sx, sz] = toScene(x, y, this.centre);
      dot.position.set(sx, 2, sz);
      this.preview.add(dot);
    }
    for (const child of this.preview.children) child.renderOrder = 10;
  }

  /** Rebuilds the street surface, e.g. after a street was changed. */
  setStreets(streets: Uint32Array) {
    const positions = this.positions!;
    const pos = (n: number) => toScene(positions[2 * n], positions[2 * n + 1], this.centre);
    if (this.streets) {
      this.scene.remove(this.streets);
      this.streets.geometry.dispose();
    }
    this.streetRecords = streets;
    this.streets = new THREE.Mesh(
      ribbons(streets.length / 4, (i) => {
        const [ax, az] = pos(streets[4 * i]);
        const [bx, bz] = pos(streets[4 * i + 1]);
        return { ax, az, bx, bz, width: STREET_WIDTH[streets[4 * i + 2]], y: 0.2 };
      }),
      new THREE.MeshLambertMaterial({ vertexColors: true }),
    );
    this.streets.receiveShadow = true;
    this.scene.add(this.streets);
    this.colorStreets(this.volume);
  }

  /**
   * The street segment nearest a screen point, if one is within 40 m:
   * `[a, b]` node ids as listed in the street records.
   */
  pickStreet(clientX: number, clientY: number): [number, number] | undefined {
    const recs = this.streetRecords;
    const positions = this.positions;
    if (!recs || !positions) return undefined;
    const p = this.groundPoint(clientX, clientY);
    if (!p) return undefined;
    const [px, py] = p;
    let best: [number, number] | undefined;
    let bestD = 40;
    for (let i = 0; i < recs.length; i += 4) {
      const [a, b] = [recs[i], recs[i + 1]];
      const d = distToSegment(px, py, positions[2 * a], positions[2 * a + 1], positions[2 * b], positions[2 * b + 1]);
      if (d < bestD) {
        bestD = d;
        best = [a, b];
      }
    }
    return best;
  }

  /** Colours streets by kind, or by daily car volume when given. */
  colorStreets(volume?: Uint32Array) {
    this.volume = volume;
    const recs = this.streetRecords;
    if (!this.streets || !recs) return;
    const colors = this.streets.geometry.getAttribute("color") as THREE.BufferAttribute;
    const count = recs.length / 4;
    let max = 1;
    if (volume) for (let i = 0; i < count; i++) max = Math.max(max, volume[recs[4 * i + 3]] ?? 0);
    const c = new THREE.Color();
    for (let i = 0; i < count; i++) {
      if (volume) {
        // Green (empty) through yellow to red (busiest street of the day).
        // Streets no car used stay grey.
        const v = volume[recs[4 * i + 3]] ?? 0;
        if (recs[4 * i + 2] === 0) c.copy(STREET_COLOR[0]);
        else if (v === 0) c.set(0xb0b4b8);
        else c.setHSL((1 - Math.sqrt(v / max)) * 0.33, 0.85, 0.45);
      } else {
        c.copy(STREET_COLOR[recs[4 * i + 2]]);
      }
      for (let v = 0; v < 4; v++) colors.setXYZ(4 * i + v, c.r, c.g, c.b);
    }
    colors.needsUpdate = true;
  }

  /**
   * Places cars (4 floats each) and transit vehicles (5 floats each) from
   * the simulation. Vehicles keep right: each is drawn offset from the
   * street centre line to the right of its direction of travel.
   */
  setMovers(cars: Float32Array, transit: Float32Array) {
    placeMovers(this.cars, cars, 4, 5, this.centre);
    placeMovers(this.transit, transit, 5, 3, this.centre, (rec, c) => c.set(TRANSIT_COLOR[rec] ?? 0xffffff));
  }

  /** Replaces all buildings with the given records. */
  setBuildings(records: Float32Array) {
    const count = records.length / STRIDE;
    if (!this.buildings || this.buildings.instanceMatrix.count < count) {
      if (this.buildings) {
        this.scene.remove(this.buildings);
        this.buildings.dispose();
      }
      const box = new THREE.BoxGeometry(1, 1, 1).translate(0, 0.5, 0);
      const capacity = Math.max(256, count * 2);
      this.buildings = new THREE.InstancedMesh(box, new THREE.MeshLambertMaterial(), capacity);
      this.buildings.castShadow = true;
      this.buildings.receiveShadow = true;
      this.scene.add(this.buildings);
    }
    const mesh = this.buildings;
    const m = new THREE.Matrix4();
    const color = new THREE.Color();
    for (let i = 0; i < count; i++) {
      const r = i * STRIDE;
      const [x, z] = toScene(records[r], records[r + 1], this.centre);
      const side = Math.sqrt(records[r + 2]);
      const height = records[r + 3] * STOREY_M;
      // Sit the building on the block corner opposite the street node, so
      // it does not cover the intersection.
      m.makeScale(side, height, side).setPosition(x + 50, 0, z - 50);
      mesh.setMatrixAt(i, m);
      mesh.setColorAt(i, dominantUseColor(records, r + 4, color));
    }
    mesh.count = count;
    mesh.instanceMatrix.needsUpdate = true;
    if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;
  }
}

/** Colour of the use with the most floor space; mixed buildings blend toward it. */
function dominantUseColor(rec: Float32Array, offset: number, out: THREE.Color): THREE.Color {
  let best = 0;
  let total = 0;
  for (let u = 0; u < 5; u++) {
    total += rec[offset + u];
    if (rec[offset + u] > rec[offset + best]) best = u;
  }
  out.set(0, 0, 0);
  for (let u = 0; u < 5; u++) out.add(USE_COLOR[u].clone().multiplyScalar(rec[offset + u] / Math.max(total, 1)));
  return out.lerp(USE_COLOR[best], 0.5);
}

/** Removes and frees everything in a group. */
function clearGroup(g: THREE.Group) {
  for (const c of [...g.children]) {
    g.remove(c);
    if (c instanceof THREE.Mesh) c.geometry.dispose();
  }
}

const LINE_PALETTE: Record<string, number[]> = {
  tram: [0xc0392b, 0xd35400, 0xa93226, 0xe74c3c],
  bus: [0x2e86c1, 0x1abc9c, 0x2471a3, 0x5dade2],
  metro: [0x8e44ad, 0x6c3483, 0xa569bd, 0x4a235a],
  rail: [0x2c3e50],
};

/** A colour per line: by vehicle, varied by the number in its name. */
export function lineColor(name: string, vehicle: string): number {
  const palette = LINE_PALETTE[vehicle] ?? LINE_PALETTE.rail;
  const n = Number(name.match(/\d+/)?.[0] ?? 0);
  return palette[n % palette.length];
}

function distToSegment(px: number, py: number, ax: number, ay: number, bx: number, by: number): number {
  const [dx, dy] = [bx - ax, by - ay];
  const t = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy || 1)));
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
}

const TRANSIT_COLOR = [0x2e86c1, 0xc0392b, 0x8e44ad, 0x2c3e50];

/** An instanced box for vehicles, drawn exaggerated so they show at city scale. */
function movers(capacity: number, [length, width, height]: number[], color: number): THREE.InstancedMesh {
  const geo = new THREE.BoxGeometry(length, height, width).translate(0, height / 2 + 0.5, 0);
  const mesh = new THREE.InstancedMesh(geo, new THREE.MeshLambertMaterial({ color }), capacity);
  mesh.count = 0;
  mesh.frustumCulled = false;
  mesh.setColorAt(0, new THREE.Color(color));
  return mesh;
}

const _m = new THREE.Matrix4();
const _q = new THREE.Quaternion();
const _p = new THREE.Vector3();
const _s = new THREE.Vector3(1, 1, 1);
const _up = new THREE.Vector3(0, 1, 0);
const _c = new THREE.Color();

function placeMovers(
  mesh: THREE.InstancedMesh,
  recs: Float32Array,
  stride: number,
  keepRightM: number,
  centre: THREE.Vector2,
  colorOf?: (kind: number, out: THREE.Color) => void,
) {
  const count = Math.min(recs.length / stride, mesh.instanceMatrix.count);
  for (let i = 0; i < count; i++) {
    const r = i * stride;
    const [dx, dy] = [recs[r + 2], recs[r + 3]];
    // Right of travel in simulation coordinates (y north) is (dy, -dx).
    const [x, z] = toScene(recs[r] + dy * keepRightM, recs[r + 1] - dx * keepRightM, centre);
    _p.set(x, 0, z);
    // Box length runs along scene x; scene z is minus simulation y.
    _q.setFromAxisAngle(_up, Math.atan2(dy, dx));
    mesh.setMatrixAt(i, _m.compose(_p, _q, _s));
    if (colorOf) {
      colorOf(recs[r + 4], _c);
      mesh.setColorAt(i, _c);
    }
  }
  mesh.count = count;
  mesh.instanceMatrix.needsUpdate = true;
  if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;
}

interface Segment {
  ax: number;
  az: number;
  bx: number;
  bz: number;
  width: number;
  y: number;
}

/** One flat quad per segment, with a colour attribute for recolouring. */
function ribbons(count: number, segment: (i: number) => Segment): THREE.BufferGeometry {
  const pos = new Float32Array(count * 12);
  const index: number[] = [];
  for (let i = 0; i < count; i++) {
    const { ax, az, bx, bz, width, y } = segment(i);
    const len = Math.hypot(bx - ax, bz - az) || 1;
    // Perpendicular, half width; extend ends so joints overlap.
    const nx = (-(bz - az) / len) * (width / 2);
    const nz = ((bx - ax) / len) * (width / 2);
    const ex = ((bx - ax) / len) * (width / 2);
    const ez = ((bz - az) / len) * (width / 2);
    const quad = [
      ax - ex + nx, y, az - ez + nz,
      ax - ex - nx, y, az - ez - nz,
      bx + ex - nx, y, bz + ez - nz,
      bx + ex + nx, y, bz + ez + nz,
    ];
    pos.set(quad, i * 12);
    const v = i * 4;
    index.push(v, v + 2, v + 1, v, v + 3, v + 2);
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  geo.setAttribute("color", new THREE.BufferAttribute(new Float32Array(count * 12).fill(1), 3));
  geo.setIndex(index);
  geo.computeVertexNormals();
  return geo;
}
