// Three.js scene: ground, streets, transit lines and buildings. Draws state
// it is given; contains no simulation rules.
import * as THREE from "three";
import { MapControls } from "three/examples/jsm/controls/MapControls.js";
import { BUILD_H, BUILT_DAY, LANE, PUBLIC, START_H, STRIDE as BUILDING_STRIDE, Site, WEALTH, buildBuildings } from "./buildings";
import { liftGeometry } from "./mesh";
import { buildParks } from "./parks";
import type { Line, Station } from "./protocol";
import type { Box } from "./terrain";
import { Roads, junctions, pairKey, recordsByPair } from "./roads";
import { SignalHeads } from "./signals";
import { Land, StreetLevels, type TerrainData } from "./terrain";
import { Fleet } from "./vehicles";
import { CARRIAGEWAY_M, SURFACE_Y } from "./roads";
import { stationGeometry, stopGeometry, tramTrack, type TransitKind } from "./stations";
import { daylight } from "./daylight";
import { Sky } from "./night";

/** How far from the middle of the world the sun's light is placed, metres. */
const SUN_DISTANCE_M = 6000;
/** Most device pixels drawn per CSS pixel. */
const MAX_PIXEL_RATIO = 2;
/** On hills, street surfaces are built from pieces this long, to follow the ground. */
const DRAPE_STEP_M = 4;
/** Side of a patch of street meshes, metres. */
const ROAD_TILE_M = 200;
/**
 * How far an edited street reaches, metres: the street levels, junction
 * plateaus and ground shaped round it, which the streets nearby drape on.
 */
const EDIT_REACH_M = 40;

/** Converts simulation metres (x east, y north) to scene coordinates. */
function toScene(x: number, y: number, centre: THREE.Vector2): [number, number] {
  return [x - centre.x, -(y - centre.y)];
}

/** Vehicle length plus a gap, metres: the spacing of bays at a terminus (as in crates/wasm). */
const BAY_M: Record<string, number> = { bus: 15, tram: 35, metro: 63, rail: 83 };

/**
 * A line's terminus at scene point `end`, whose line leaves towards `next`:
 * a paved stand reaching back from the last stop with room for three
 * vehicles in a row (where they wait between trips), a platform along it
 * with a shelter in the line's colour, and for metro an entrance pavilion.
 */
function terminus(
  end: [number, number],
  next: [number, number],
  vehicle: string,
  color: number,
  lift: (x: number, z: number) => number,
): THREE.Group {
  const g = new THREE.Group();
  const [ex, ez] = end;
  const len0 = Math.hypot(ex - next[0], ez - next[1]) || 1;
  // Unit vector pointing back, away from the line.
  const bx = (ex - next[0]) / len0;
  const bz = (ez - next[1]) / len0;
  const bay = BAY_M[vehicle] ?? 15;
  const length = 3 * bay;
  const y = lift(ex, ez);
  const yaw = Math.atan2(-bz, bx);
  const concrete = new THREE.MeshLambertMaterial({ color: 0xb9b4aa, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -4 });
  const kerb = new THREE.MeshLambertMaterial({ color: 0xdedad2 });
  const tint = new THREE.MeshLambertMaterial({ color });
  const at = (along: number, side: number, h: number, w: number, l: number, height: number, mat: THREE.Material) => {
    const m = new THREE.Mesh(new THREE.BoxGeometry(l, height, w), mat);
    // `along` back from the last stop, `side` metres to the right of the way out.
    const rx = -bz;
    const rz = bx;
    m.position.set(ex + bx * along - rx * side, y + h + height / 2, ez + bz * along - rz * side);
    m.rotation.y = yaw;
    return m;
  };
  // The stand the vehicles wait on, centred on their lane (3 m right of the centre line).
  g.add(at(length / 2 - bay / 2, 3, 0.05, 7, length + 4, 0.12, concrete));
  // Platform and shelter beside it, on the passengers' side.
  g.add(at(length / 2 - bay / 2, 8, 0.05, 3, length, 0.3, kerb));
  g.add(at(length / 2 - bay / 2, 8.6, 3.1, 2.6, Math.min(length * 0.6, 30), 0.25, tint));
  for (const k of [-1, 1]) g.add(at(length / 2 - bay / 2 + k * Math.min(length * 0.25, 12), 9.5, 0.35, 0.25, 0.25, 2.8, kerb));
  if (vehicle === "metro") {
    // Stairs down: a glass-roofed pavilion at the platform's end.
    g.add(at(-bay / 2 + 4, 10, 0.3, 6, 8, 3.2, new THREE.MeshLambertMaterial({ color: 0x9fb8c8 })));
    g.add(at(-bay / 2 + 4, 10, 3.5, 6.6, 8.6, 0.3, tint));
  }
  return g;
}

export class CityScene {
  readonly renderer: THREE.WebGLRenderer;
  readonly scene = new THREE.Scene();
  readonly camera: THREE.PerspectiveCamera;
  readonly controls: MapControls;
  private centre = new THREE.Vector2();
  private positions?: Float32Array;
  private volume?: Uint32Array;
  private land?: Land;
  /** Whether the ground grid is drawn: only while a road is being drawn. */
  private gridOn = false;
  private levels = new StreetLevels(new Uint32Array(), new Float32Array(), new Float32Array());
  private bridges?: Uint8Array;
  /** Street meshes in square patches, so an edit redraws only the patches near it. */
  private roadTiles = new Map<number, { roads: Roads; box: Box }>();
  /** What each drawn street looked like, by `pairKey`, to find what an edit changed. */
  private drawnStreets = new Map<number, { sig: string; box: Box }>();
  private streetRecords?: Uint32Array;
  private buildings?: THREE.Group;
  private parkRecords: Float32Array = new Float32Array();
  private parks?: THREE.Group;
  /** Buildings going up today, with when work starts and ends (s). */
  private sites: { site: Site; start: number; end: number }[] = [];
  private sun: THREE.DirectionalLight;
  private hemi: THREE.HemisphereLight;
  private sky = new Sky();
  /** Side of the world, metres: what the sun's shadows must cover. */
  private worldSize = 4000;
  private lines = new THREE.Group();
  /** Stations, stops and tram track: built things, always shown. */
  private transit = new THREE.Group();
  private transitMat = new THREE.MeshLambertMaterial({ vertexColors: true });
  private preview = new THREE.Group();
  /** See-through model of what a click would build, and what it shows (see `setGhost`). */
  private ghost = new THREE.Group();
  private ghostKey = "";
  /** Streets at each node: the node at the other end and the street's kind. */
  private around = new Map<number, [number, number][]>();
  private fleet = new Fleet(20000, 400);
  private signalHeads = new SignalHeads();

  constructor(canvas: HTMLCanvasElement) {
    // A stencil, so that see-through previews are not shaded twice where they overlap.
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, stencil: true });
    // Phones report up to 3 device pixels per CSS pixel; past 2 the extra
    // detail is hard to see but the pixels to shade more than double.
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, MAX_PIXEL_RATIO));
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFShadowMap;
    // Buildings under construction are cut off at the height built so far.
    this.renderer.localClippingEnabled = true;
    this.scene.background = new THREE.Color(0xcfd8dc);
    this.scene.fog = new THREE.Fog(0xcfd8dc, 6000, 14000);

    this.camera = new THREE.PerspectiveCamera(45, 1, 5, 30000);
    this.camera.position.set(700, 1100, 1500);
    // A mouse drag stops the moment its button is released; only touch
    // keeps a short glide after the finger lifts, as phone maps do. This
    // listener is added before the controls' own, so it decides first.
    canvas.addEventListener("pointerdown", (e) => {
      this.controls.enableDamping = e.pointerType === "touch";
    });
    this.controls = new MapControls(this.camera, canvas);
    this.controls.maxPolarAngle = Math.PI * 0.45;
    // Close enough to see people on the sidewalk at life size.
    this.controls.minDistance = 40;
    this.controls.maxDistance = 12000;
    this.controls.screenSpacePanning = false; // pan along the ground
    this.setBuilding(false);

    this.hemi = new THREE.HemisphereLight(0xffffff, 0x8d8a7a, 1.6);
    this.scene.add(this.hemi);
    // The sun by day, the moon by night: one light that casts shadows.
    const sun = (this.sun = new THREE.DirectionalLight(0xfff4e0, 2.2));
    sun.castShadow = true;
    sun.shadow.mapSize.set(4096, 4096);
    sun.shadow.normalBias = 0.4;
    this.scene.add(sun, this.sky.dome);
    this.setSkyTime(12 * 3600);

    this.scene.add(this.fleet.cars, this.fleet.beams, this.fleet.transit, this.fleet.walkers, this.fleet.cyclists, this.lines, this.transit, this.preview, this.ghost, this.signalHeads.group);

    window.addEventListener("resize", () => this.resize());
    this.resize();
    canvas.addEventListener("webglcontextrestored", () => this.invalidate());
    // Draws only when something changed: the camera moved (or is still
    // gliding to a stop), or the city did. A paused city that is not being
    // looked around costs nothing.
    this.renderer.setAnimationLoop(() => {
      const moved = this.controls.update();
      if (moved) {
        const dist = this.camera.position.distanceTo(this.controls.target);
        // People and vehicles grow only when seen from far away.
        this.fleet.setViewDistance(dist);
        // Keep the near plane as far out as the view allows, for depth precision.
        const near = THREE.MathUtils.clamp(dist * 0.1, 2, 20);
        if (Math.abs(near - this.camera.near) > 0.5) {
          this.camera.near = near;
          this.camera.updateProjectionMatrix();
        }
      }
      if (!moved && !this.dirty) return;
      this.dirty = false;
      this.renderer.render(this.scene, this.camera);
    });
  }

  private dirty = true;

  /** Asks for the scene to be drawn again on the next frame. */
  invalidate() {
    this.dirty = true;
  }

  /**
   * Mouse buttons: right-drag always pans and middle-drag turns. Left-drag
   * also pans while just looking, and is free for clicks while building.
   */
  setBuilding(building: boolean) {
    this.invalidate();
    this.controls.mouseButtons = {
      LEFT: building ? null : THREE.MOUSE.PAN,
      MIDDLE: THREE.MOUSE.ROTATE,
      RIGHT: THREE.MOUSE.PAN,
    };
    // Touch: while looking, one finger pans and two pinch to zoom and drag
    // to turn. While building, one finger taps and two fingers pan and zoom.
    this.controls.touches = {
      ONE: building ? null : THREE.TOUCH.PAN,
      TWO: building ? THREE.TOUCH.DOLLY_PAN : THREE.TOUCH.DOLLY_ROTATE,
    };
  }

  /**
   * Moves the view from held keys: `forward`/`right` in -1..1 slide over
   * the ground, `turn` in -1..1 orbits, `zoom` in -1..1 moves closer or
   * further. Speed scales with height so it feels the same at any zoom.
   */
  nudge(dt: number, forward: number, right: number, turn: number, zoom: number) {
    this.invalidate();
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
    this.invalidate();
    const { innerWidth: w, innerHeight: h } = window;
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
  }

  /**
   * Sets up the ground for a square world of `size` metres, on `terrain`
   * (hills and water) or flat land.
   */
  setWorld(size: number, terrain?: TerrainData) {
    this.invalidate();
    this.centre.set(size / 2, size / 2);
    if (this.land) {
      this.scene.remove(this.land.group);
      this.land.dispose();
    }
    this.land = new Land(terrain, size, (x, y) => toScene(x, y, this.centre));
    // A new world: every street patch is drawn afresh.
    for (const { roads } of this.roadTiles.values()) {
      this.scene.remove(roads.group);
      roads.dispose();
    }
    this.roadTiles.clear();
    this.drawnStreets.clear();
    this.land.showGrid(this.gridOn);
    this.scene.add(this.land.group);
    this.worldSize = size;
    this.fitShadows();
    const d = Math.min(size, 4000);
    const mid = this.land.height(size / 2, size / 2);
    this.camera.position.set(-0.2 * d, 0.55 * d + mid, 0.75 * d);
    this.controls.target.set(0, mid, 0);
    this.setBuildings(new Float32Array());
    this.setMovers(new Float32Array(), new Float32Array());
  }

  /**
   * Turns the view to the middle of the streets (`streets` as in the
   * network message, over node `positions` in metres), keeping the
   * camera's angle and distance: an opened city may lie anywhere on its
   * land.
   */
  lookAtStreets(positions: Float32Array, streets: Uint32Array) {
    let [sx, sy, n] = [0, 0, 0];
    for (let i = 0; i + 3 < streets.length; i += 4) {
      for (const node of [streets[i], streets[i + 1]]) {
        sx += positions[2 * node];
        sy += positions[2 * node + 1];
        n++;
      }
    }
    if (!n) return;
    const [mx, my] = [sx / n, sy / n];
    const [x, z] = toScene(mx, my, this.centre);
    const target = this.controls.target;
    const offset = this.camera.position.clone().sub(target);
    target.set(x, this.land?.height(mx, my) ?? 0, z);
    this.camera.position.copy(target).add(offset);
    this.invalidate();
  }

  /** Where the camera is, for a bug report (see report.ts). */
  cameraState() {
    const p = this.camera.position;
    const t = this.controls.target;
    return {
      position: [p.x, p.y, p.z] as [number, number, number],
      target: [t.x, t.y, t.z] as [number, number, number],
      fov: this.camera.fov,
      lookingAt: [t.x + this.centre.x, this.centre.y - t.z] as [number, number],
      distance: p.distanceTo(t),
    };
  }

  /** Puts the camera back where a bug report says it was. */
  setCamera(position: [number, number, number], target: [number, number, number]) {
    this.controls.target.set(...target);
    this.camera.position.set(...position);
    this.controls.update();
    this.fleet.setViewDistance(this.camera.position.distanceTo(this.controls.target));
    this.invalidate();
  }

  /**
   * The map as it looks now (without the HUD), as a JPEG data URL no wider
   * than `maxWidth` pixels. Drawn afresh here: the canvas keeps no copy of
   * its last frame.
   */
  snapshot(maxWidth = 1600): string {
    this.renderer.render(this.scene, this.camera);
    const src = this.renderer.domElement;
    const k = Math.min(1, maxWidth / Math.max(1, src.width));
    const out = document.createElement("canvas");
    out.width = Math.max(1, Math.round(src.width * k));
    out.height = Math.max(1, Math.round(src.height * k));
    out.getContext("2d")!.drawImage(src, 0, 0, out.width, out.height);
    return out.toDataURL("image/jpeg", 0.85);
  }

  /** Shows or hides the faint 100 m ground grid, a guide while drawing roads. */
  showGrid(on: boolean) {
    this.invalidate();
    this.gridOn = on;
    this.land?.showGrid(on);
  }

  /** Shows or hides the transit lines drawn along the streets. */
  showLines(on: boolean) {
    this.invalidate();
    this.lines.visible = on;
  }

  /** Ground height at a point, simulation metres. */
  groundHeight(x: number, y: number): number {
    return this.land?.height(x, y) ?? 0;
  }

  /**
   * Where traffic runs at a point: the surface of the nearest street,
   * else the ground. Never below the ground as drawn, so that a street
   * draped by this never has the ground showing through it.
   */
  streetHeight(x: number, y: number): number {
    const ground = this.groundHeight(x, y);
    const street = this.levels.nearest(x, y, 30);
    return street ? Math.max(street.h, ground) : ground;
  }

  /** Longest piece of a street surface: short on hills, to follow the ground. */
  private get drapeStep(): number {
    return this.land?.hilly && this.land.relief > 0.5 ? DRAPE_STEP_M : Infinity;
  }

  /** `streetHeight` at a scene point. */
  private sceneLift = (sx: number, sz: number) => this.streetHeight(sx + this.centre.x, -sz + this.centre.y);

  /** Redraws streets and transit lines, e.g. after an edit. */
  setNetwork(
    positions: Float32Array,
    streets: Uint32Array,
    lines: Line[],
    heights: Float32Array = new Float32Array(),
    bridges?: Uint8Array,
    signals: Uint32Array = new Uint32Array(),
    stations: Station[] = [],
    ground?: Float32Array,
  ) {
    this.invalidate();
    this.positions = positions;
    this.bridges = bridges;
    this.levels = new StreetLevels(streets, positions, heights);
    const changed = this.streetChanges(streets, bridges?.length === streets.length / 4 ? bridges : undefined);
    // The ground as the simulation graded it to the new streets.
    this.land?.setHeights(ground);
    // Ground near changed streets moved: lay the parks on it again, or they
    // sink under (or float over) the re-levelled grass.
    if (this.parks || this.parkRecords.length > 0) this.setParks(this.parkRecords);
    this.setStreets(streets, changed);
    const pos = (n: number) => toScene(positions[2 * n], positions[2 * n + 1], this.centre);
    this.signalHeads.set(signals, streets, positions, pos, this.sceneLift);
    clearGroup(this.lines);
    for (const child of this.transit.children) (child as THREE.Mesh).geometry?.dispose();
    this.transit.clear();
    // Streets at each node, for which way a station faces and how wide the street is.
    const around = (this.around = new Map<number, [number, number][]>());
    for (let i = 0; i < streets.length; i += 4) {
      if (streets[i + 2] === 4) continue; // removed
      for (const [a, b] of [[streets[i], streets[i + 1]], [streets[i + 1], streets[i]]]) {
        const list = around.get(a) ?? [];
        list.push([b, streets[i + 2]]);
        around.set(a, list);
      }
    }
    const kerb = (a: number, b: number) => this.kerb(a, b);
    const isStation = new Set(stations.map((st) => `${st.vehicle}:${st.node}`));
    const place = (geo: THREE.BufferGeometry, a: number, b: number, back = false) => this.transit.add(this.placeTransit(geo, a, b, back));
    // Each frequency line is one route per direction: draw each name once.
    const seen = new Set<string>();
    const startColor = new Map<string, number>();
    for (const line of lines) {
      if (seen.has(line.name)) continue;
      seen.add(line.name);
      // Along the streets the vehicles take, not straight from stop to stop.
      const way = line.path?.length ? line.path : line.nodes;
      const color = lineColor(line.name, line.vehicle);
      const geo = ribbons(way.length - 1, (i) => {
        const [ax, az] = pos(way[i]);
        const [bx, bz] = pos(way[i + 1]);
        return { ax, az, bx, bz, width: 2.4, y: 0.35 };
      }, this.drapeStep);
      // A coloured track down the street, drawn over the road markings.
      const mat = new THREE.MeshLambertMaterial({
        color,
        polygonOffset: true,
        polygonOffsetFactor: -5,
        polygonOffsetUnits: -20,
      });
      liftGeometry(geo, this.sceneLift);
      this.lines.add(new THREE.Mesh(geo, mat));
      if (way.length < 2) continue;
      const kind = line.vehicle as TransitKind;
      const accent = new THREE.Color(color);
      // A station faces the way its first line leaves.
      const key = `${line.vehicle}:${way[0]}`;
      if (!startColor.has(key)) startColor.set(key, color);
      // Stops between stations: a shelter or platform on the right-hand kerb.
      for (const node of line.nodes) {
        if (isStation.has(`${line.vehicle}:${node}`)) continue;
        const i = way.indexOf(node);
        if (i < 0) continue;
        const next = i + 1 < way.length ? way[i + 1] : way[i - 1];
        place(stopGeometry(kind, accent), node, next, i + 1 >= way.length);
      }
      // A line end with no station: a stand where vehicles lay over.
      for (const [end, next] of [
        [way[0], way[1]],
        [way[way.length - 1], way[way.length - 2]],
      ] as [number, number][]) {
        if (!isStation.has(`${line.vehicle}:${end}`)) this.lines.add(terminus(pos(end), pos(next), line.vehicle, color, this.sceneLift));
      }
      if (kind === "tram") {
        const geo = tramTrack(way.map(pos), SURFACE_Y.road);
        liftGeometry(geo, this.sceneLift);
        const m = new THREE.Mesh(geo, new THREE.MeshLambertMaterial({ vertexColors: true, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -8 }));
        m.receiveShadow = true;
        this.transit.add(m);
      }
    }
    for (const st of stations) {
      const kind = st.vehicle as TransitKind;
      const key = `${st.vehicle}:${st.node}`;
      if (st.dir) {
        // Placed beside its street: it stands where the simulation sited it.
        const [x, y] = [positions[2 * st.node], positions[2 * st.node + 1]];
        const color = startColor.get(key) ?? STATION_COLOR[kind];
        this.transit.add(this.sitedStation(kind, new THREE.Color(color), [x, y], st.dir, st.outline ?? []));
        continue;
      }
      // The way its line leaves, else along any street there.
      const line = lines.find((l) => l.vehicle === st.vehicle && (l.path?.length ? l.path : l.nodes)[0] === st.node);
      const way = line ? (line.path?.length ? line.path : line.nodes) : undefined;
      // Metro runs straight underground: its stations line up with a street instead.
      const next = way && way.length > 1 && kind !== "metro" ? way[1] : around.get(st.node)?.[0]?.[0];
      if (next === undefined) continue;
      const color = startColor.get(key) ?? STATION_COLOR[kind];
      place(stationGeometry(kind, new THREE.Color(color), kerb(st.node, next)), st.node, next);
    }
  }

  /** Half the carriageway of the street from node `a` to `b`: how far out its kerb is, metres. */
  private kerb(a: number, b: number): number {
    return (CARRIAGEWAY_M[this.around.get(a)?.find(([n]) => n === b)?.[1] ?? 1] ?? 8) / 2;
  }

  /**
   * A transit model in its local frame (x along node `a` to `b`, or back
   * the other way, z out from the right kerb) placed at node `a`.
   */
  private placeTransit(geo: THREE.BufferGeometry, a: number, b: number, back = false): THREE.Mesh {
    const positions = this.positions!;
    const pos = (n: number) => toScene(positions[2 * n], positions[2 * n + 1], this.centre);
    const [ax, az] = pos(a);
    const [bx, bz] = pos(b);
    const len = Math.hypot(bx - ax, bz - az) || 1;
    let [dx, dz] = [(bx - ax) / len, (bz - az) / len];
    if (back) [dx, dz] = [-dx, -dz];
    const off = this.kerb(a, b);
    const m = new THREE.Mesh(geo, this.transitMat);
    const [x, z] = [ax - dz * off, az + dx * off];
    m.position.set(x, this.sceneLift(ax, az), z);
    m.rotation.y = Math.atan2(-dz, dx);
    m.castShadow = true;
    m.receiveShadow = true;
    return m;
  }

  /**
   * Shows what a click would build, see-through, where it would stand:
   * `make` builds it (in scene coordinates, e.g. with `stationModel`),
   * called again only when `key` changes. `ok` false tints it red: the
   * click would not build it there (or would take it down). No `make`
   * clears it.
   */
  setGhost(key: string, ok = true, make?: () => THREE.Object3D | undefined) {
    const full = make ? `${key}|${ok}` : "";
    if (full === this.ghostKey) return;
    this.ghostKey = full;
    this.invalidate();
    // The ghost's geometry and materials are its own (stations' shared one aside).
    this.ghost.traverse((o) => {
      if (!(o instanceof THREE.Mesh)) return;
      o.geometry.dispose();
      if (o.material !== this.transitMat) (o.material as THREE.Material).dispose();
    });
    this.ghost.clear();
    const model = make?.();
    if (!model) return;
    // A tint of its own colours, or red. Drawn after the city, over
    // whatever stands there now (the building it would replace, the
    // street it stands by), so it is always in plain view.
    const mat = ok
      ? new THREE.MeshLambertMaterial({ vertexColors: true, transparent: true, opacity: GHOST_OPACITY, emissive: new THREE.Color(GHOST_TINT), emissiveIntensity: 0.18 })
      : new THREE.MeshLambertMaterial({ color: GHOST_BAD, transparent: true, opacity: GHOST_OPACITY, emissive: new THREE.Color(GHOST_BAD), emissiveIntensity: 0.4 });
    // Just before it draws, forget the city's depths: the model hides
    // its own far side but nothing of the city hides it.
    const clear = new THREE.Mesh(new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute([0, 0, 0, 0, 0, 0, 0, 0, 0], 3)), new THREE.MeshBasicMaterial({ transparent: true, opacity: 0 }));
    clear.frustumCulled = false;
    clear.renderOrder = GHOST_ORDER - 1;
    clear.onBeforeRender = (renderer) => renderer.clearDepth();
    this.ghost.add(clear);
    model.traverse((o) => {
      if (!(o instanceof THREE.Mesh)) return;
      const old = o.material as THREE.Material | THREE.Material[];
      // Shared materials (stations') stay; ones made for the model go.
      for (const m of Array.isArray(old) ? old : [old]) if (m !== this.transitMat) m.dispose();
      o.material = mat;
      o.castShadow = false;
      o.receiveShadow = false;
      o.renderOrder = GHOST_ORDER;
    });
    this.ghost.add(model);
  }

  /**
   * A station of `kind` whose stop is at `at` on its street's centre line
   * (simulation metres), facing `dir` along the street and standing on the
   * right of it; `outline` is the ground it takes (`Sim.station_site`),
   * whose front starts at the kerb.
   */
  sitedStation(kind: TransitKind, accent: THREE.Color, at: [number, number], dir: [number, number], outline: number[]): THREE.Mesh {
    const [dx, dy] = dir;
    // Right of the way it faces, in simulation metres (y north).
    const [rx, ry] = [dy, -dx];
    const kerb = outline.length >= 2 ? (outline[0] - at[0]) * rx + (outline[1] - at[1]) * ry : 4;
    const m = new THREE.Mesh(stationGeometry(kind, accent, kerb), this.transitMat);
    const [sx, sz] = toScene(at[0] + rx * kerb, at[1] + ry * kerb, this.centre);
    m.position.set(sx, this.streetHeight(at[0], at[1]), sz);
    // Scene z runs south: the model's x axis turns to (dx, -dy).
    m.rotation.y = Math.atan2(dy, dx);
    m.castShadow = true;
    m.receiveShadow = true;
    return m;
  }

  /** A station as `sitedStation` places it, in its colour before any line starts there. */
  siteModel(kind: TransitKind, at: [number, number], dir: [number, number], outline: number[]): THREE.Object3D {
    return this.sitedStation(kind, new THREE.Color(STATION_COLOR[kind]), at, dir, outline);
  }

  /**
   * A station (`stop` false) or a stop of `kind` at node `node`, facing
   * along the street to `toward` (or back from it), as the scene draws
   * one built there. Without `toward`, along the first street there, as a
   * new station stands. Undefined if no street meets the node.
   */
  stationModel(kind: TransitKind, node: number, stop: boolean, toward?: number, back = false): THREE.Object3D | undefined {
    const next = toward ?? this.around.get(node)?.[0]?.[0];
    if (next === undefined || !this.positions) return undefined;
    const accent = new THREE.Color(STATION_COLOR[kind]);
    const geo = stop ? stopGeometry(kind, accent) : stationGeometry(kind, accent, this.kerb(node, next));
    return this.placeTransit(geo, node, next, back);
  }

  /** Traffic lights on every street into junction `node`, as switching them on puts them up. */
  signalsModel(node: number): THREE.Object3D | undefined {
    const ends = this.around.get(node);
    if (!ends?.length || !this.positions || !this.streetRecords) return undefined;
    const approaches = new Uint32Array(ends.flatMap(([from]) => [node, from, 0]));
    const heads = new SignalHeads();
    const positions = this.positions;
    heads.set(approaches, this.streetRecords, positions, (n) => toScene(positions[2 * n], positions[2 * n + 1], this.centre), this.sceneLift);
    return heads.group;
  }

  /**
   * What the city puts up on a lot: a park (`floors` 0) on its corners
   * (front start, front end, back end, back start), else a public
   * building of `floors` storeys covering `footprint` m², as in
   * `Sim.buildings`. `lane` for a lot no van can reach; `kind` (2 school,
   * 3 library, 4 clinic, 5 high school, 6 college) picks the model the
   * city builds for it.
   */
  lotModel(corners: [number, number][], footprint: number, floors: number, lane = false, kind = 0): THREE.Object3D {
    const toS = (x: number, y: number) => toScene(x, y, this.centre);
    const ground = (x: number, y: number) => this.groundHeight(x, y);
    if (floors <= 0) return buildParks(new Float32Array([...corners.flat(), 0]), toS, ground);
    const [[x0, y0], [x1, y1], , [x3, y3]] = corners;
    const record = new Float32Array(BUILDING_STRIDE);
    record.set([x0, y0, x1, y1, Math.hypot(x3 - x0, y3 - y0), footprint, floors]);
    // Civic floor space only; the neighbourhood's wealth halfway.
    record[11] = footprint * floors;
    record[BUILT_DAY] = -1;
    record[WEALTH] = 0.5;
    record[LANE] = lane ? 1 : 0;
    // The model the city builds for this kind (school, library, clinic).
    record[PUBLIC] = kind;
    return buildBuildings(record, toS, ground);
  }

  /** Where a screen point hits the ground, in simulation metres. */
  groundPoint(clientX: number, clientY: number): [number, number] | undefined {
    if (!this.land) return undefined;
    const ndc = new THREE.Vector2((clientX / window.innerWidth) * 2 - 1, -(clientY / window.innerHeight) * 2 + 1);
    const ray = new THREE.Raycaster();
    ray.setFromCamera(ndc, this.camera);
    const hit = ray.intersectObject(this.land.ground)[0];
    if (!hit) return undefined;
    return [hit.point.x + this.centre.x, -hit.point.z + this.centre.y];
  }

  /**
   * Shows a drawing in progress: a polyline through `points` (metres) and
   * a dot on each of `dots`.
   */
  setPreview(points: [number, number][], dots: [number, number][], color: number, width: number) {
    this.setPreviewLayers([{ line: points, width, dots, dot: Math.max(8, width), color }]);
  }

  /** Ground metres one screen pixel covers at the centre of the view, for markers of a steady size on screen. */
  metresPerPixel(): number {
    const d = this.camera.position.distanceTo(this.controls.target);
    return (2 * d * Math.tan((this.camera.fov * Math.PI) / 360)) / Math.max(1, window.innerHeight);
  }

  /**
   * Shows a drawing in progress as layers drawn in order, over everything
   * else. Everything lies flat on the street surface (or the ground), so
   * that a ring marks the very spot under it from any angle: drawn over
   * everything, a marker raised even a few metres looks set off from its
   * point once the camera tilts.
   */
  setPreviewLayers(layers: PreviewLayer[]) {
    this.invalidate();
    clearGroup(this.preview);
    // Dots and rings keep the size on screen they would have at the
    // centre of the view, also nearer the horizon.
    const eye = this.camera.position;
    const centre = Math.max(1, eye.distanceTo(this.controls.target));
    const at = new THREE.Vector3();
    const place = (m: THREE.Mesh, x: number, y: number) => {
      const [sx, sz] = toScene(x, y, this.centre);
      m.position.set(sx, PREVIEW_LIFT_M + this.streetHeight(x, y), sz);
      m.scale.setScalar(Math.max(0.25, Math.min(4, eye.distanceTo(at.copy(m.position)) / centre)));
    };
    let order = 10;
    for (const l of layers) {
      // Each layer marks the stencil with its own number and draws only
      // where it has not drawn yet, so where its pieces overlap (at a
      // joint, or two streets at a junction) it is not shaded twice.
      const mat = new THREE.MeshBasicMaterial({
        color: l.color,
        transparent: true,
        opacity: l.opacity ?? 0.75,
        depthTest: false,
        side: THREE.DoubleSide,
        stencilWrite: true,
        stencilRef: 1 + (order % 255),
        stencilFunc: THREE.NotEqualStencilFunc,
        stencilZPass: THREE.ReplaceStencilOp,
      });
      const add = (m: THREE.Mesh) => {
        m.renderOrder = order;
        this.preview.add(m);
      };
      for (const pts of [l.line ?? [], ...(l.paths ?? [])]) {
        if (pts.length < 2) continue;
        const geo = ribbons(pts.length - 1, (i) => {
          const [ax, az] = toScene(pts[i][0], pts[i][1], this.centre);
          const [bx, bz] = toScene(pts[i + 1][0], pts[i + 1][1], this.centre);
          return { ax, az, bx, bz, width: l.width ?? 4, y: PREVIEW_LIFT_M };
        }, this.drapeStep);
        liftGeometry(geo, this.sceneLift);
        add(new THREE.Mesh(geo, mat));
      }
      if (l.dots?.length) {
        const geo = new THREE.CircleGeometry(l.dot ?? 8, 24).rotateX(-Math.PI / 2);
        for (const [x, y] of l.dots) {
          const dot = new THREE.Mesh(geo, mat);
          place(dot, x, y);
          add(dot);
        }
      }
      if (l.rings?.length) {
        const r = l.ring ?? 10;
        const geo = new THREE.RingGeometry(r * 0.62, r, 40).rotateX(-Math.PI / 2);
        for (const [x, y] of l.rings) {
          const ring = new THREE.Mesh(geo, mat);
          place(ring, x, y);
          add(ring);
        }
      }
      order++;
    }
  }

  /**
   * Where the streets changed since they were last drawn: a box round
   * each street added, removed or moved (or whose ends changed level),
   * grown by the reach of the junctions, street levels and ground shaped
   * round it. Undefined when nothing was drawn before.
   */
  private streetChanges(streets: Uint32Array, bridges?: Uint8Array): Box[] | undefined {
    const positions = this.positions!;
    const heights = this.levels.heights;
    // Each street (both directions of a two-way street are one) as drawn now.
    const now = new Map<number, { sig: string; box: Box }>();
    for (let i = 0; i < streets.length / 4; i++) {
      const [a, b, kind] = [streets[4 * i], streets[4 * i + 1], streets[4 * i + 2]];
      if (kind === 4 || a === b) continue;
      const [ax, ay, bx, by] = [positions[2 * a], positions[2 * a + 1], positions[2 * b], positions[2 * b + 1]];
      const box: Box = [Math.min(ax, bx), Math.min(ay, by), Math.max(ax, bx), Math.max(ay, by)];
      const pair = pairKey(a, b);
      const sig = `${kind}|${bridges?.[i] ?? 0}|${ax},${ay},${bx},${by}|${heights[a] ?? 0},${heights[b] ?? 0}`;
      const seen = now.get(pair);
      now.set(pair, { sig: seen ? `${seen.sig}/${sig}` : sig, box });
    }
    const before = this.drawnStreets;
    this.drawnStreets = now;
    if (before.size === 0) return undefined;
    const R = EDIT_REACH_M;
    const reach = (b: Box): Box => [b[0] - R, b[1] - R, b[2] + R, b[3] + R];
    const changed: Box[] = [];
    for (const [pair, s] of now) if (before.get(pair)?.sig !== s.sig) changed.push(reach(s.box));
    for (const [pair, s] of before) if (!now.has(pair)) changed.push(reach(s.box));
    return changed;
  }

  /**
   * Rebuilds the street surfaces after a street was changed: only the
   * patches that reach into the `changed` areas (see `streetChanges`),
   * all of them when it is undefined.
   */
  private setStreets(streets: Uint32Array, changed?: Box[]) {
    this.invalidate();
    const positions = this.positions!;
    this.streetRecords = streets;
    const bridges = this.bridges?.length === streets.length / 4 ? this.bridges : undefined;
    const T = ROAD_TILE_M;
    const tileOf = (x: number, y: number) => Math.floor(x / T) * 100003 + Math.floor(y / T);

    const tiles = new Map<number, Box>();
    const grow = (t: number, b: Box) => {
      const box = tiles.get(t);
      if (box) {
        box[0] = Math.min(box[0], b[0]);
        box[1] = Math.min(box[1], b[1]);
        box[2] = Math.max(box[2], b[2]);
        box[3] = Math.max(box[3], b[3]);
      } else tiles.set(t, [...b]);
    };
    // Each street record is drawn by the patch its midpoint is in, each
    // junction by the patch its node is in.
    const recsIn = new Map<number, number[]>();
    const nodesIn = new Map<number, number[]>();
    const push = (m: Map<number, number[]>, t: number, i: number) => {
      const list = m.get(t);
      if (list) list.push(i);
      else m.set(t, [i]);
    };
    for (let i = 0; i < streets.length / 4; i++) {
      const [a, b, kind] = [streets[4 * i], streets[4 * i + 1], streets[4 * i + 2]];
      if (kind === 4 || a === b) continue;
      const [ax, ay, bx, by] = [positions[2 * a], positions[2 * a + 1], positions[2 * b], positions[2 * b + 1]];
      const t = tileOf((ax + bx) / 2, (ay + by) / 2);
      push(recsIn, t, i);
      grow(t, [Math.min(ax, bx) - 20, Math.min(ay, by) - 20, Math.max(ax, bx) + 20, Math.max(ay, by) + 20]);
    }
    const J = junctions(streets);
    for (const [n, r] of J.sideRadius) {
      const [x, y] = [positions[2 * n], positions[2 * n + 1]];
      const t = tileOf(x, y);
      push(nodesIn, t, n);
      grow(t, [x - r, y - r, x + r, y + r]);
    }

    const dirty = (box: Box) => !changed || changed.some((c) => c[0] <= box[2] && box[0] <= c[2] && c[1] <= box[3] && box[1] <= c[3]);

    for (const [t, old] of this.roadTiles) {
      const box = tiles.get(t);
      if (box && !dirty(old.box) && !dirty(box)) continue;
      this.scene.remove(old.roads.group);
      old.roads.dispose();
      this.roadTiles.delete(t);
    }
    // Tiles in ascending order, so the scene never depends on map order.
    for (const t of [...tiles.keys()].sort((p, q) => p - q)) {
      if (this.roadTiles.has(t)) continue;
      const roads = new Roads(
        streets,
        (n) => toScene(positions[2 * n], positions[2 * n + 1], this.centre),
        this.sceneLift,
        bridges,
        (sx, sz) => this.groundHeight(sx + this.centre.x, -sz + this.centre.y),
        this.drapeStep,
        recsIn.get(t) ?? [],
        nodesIn.get(t) ?? [],
        J,
      );
      this.scene.add(roads.group);
      this.roadTiles.set(t, { roads, box: tiles.get(t)! });
    }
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
    this.invalidate();
    this.volume = volume;
    const recs = this.streetRecords;
    if (!recs) return;
    const byPair = recordsByPair(recs);
    for (const { roads } of this.roadTiles.values()) roads.color(volume, recs, byPair);
  }

  /**
   * Places cars (5 floats each), transit vehicles (5 floats each) and
   * people walking or cycling (7 floats each).
   */
  setMovers(cars: Float32Array, transit: Float32Array, people: Float32Array = new Float32Array(), lights?: Uint8Array) {
    this.invalidate();
    // No traffic day to show: lights stay as they were (all green at first).
    if (lights) this.signalHeads.show(lights);
    const toS = (x: number, y: number) => toScene(x, y, this.centre);
    const level = (x: number, y: number) => this.streetHeight(x, y);
    this.fleet.set(cars, transit, toS, level);
    this.fleet.setPeople(people, toS, level);
  }

  /**
   * The parks to lay out with the next [`setNetwork`], which re-levels the
   * ground first: a street edit can cut a park's lot and move the ground.
   */
  setParkRecords(records: Float32Array) {
    this.parkRecords = records;
  }

  /** The city's parks: `PARK_STRIDE` floats per piece (see `Sim.parks`). */
  setParks(records: Float32Array) {
    this.invalidate();
    this.parkRecords = records;
    if (this.parks) {
      this.scene.remove(this.parks);
      this.parks.traverse((o) => {
        if (o instanceof THREE.Mesh) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
    }
    this.parks = buildParks(records, (x, y) => toScene(x, y, this.centre), (x, y) => this.groundHeight(x, y));
    this.scene.add(this.parks);
  }

  /**
   * Replaces all buildings with the given records. Buildings not yet
   * finished at the start of day `today` are drawn as construction sites:
   * [`setTimeOfDay`] shows each from the hour its crew starts and raises
   * it until the hour it is done, which may be tomorrow. Without `today`,
   * all are finished.
   */
  setBuildings(records: Float32Array, today = -1) {
    this.invalidate();
    if (this.buildings) {
      this.scene.remove(this.buildings);
      this.buildings.traverse((o) => {
        if (o instanceof THREE.Mesh) o.geometry.dispose();
      });
    }
    for (const s of this.sites) {
      this.scene.remove(s.site.group);
      s.site.dispose();
    }
    this.sites = [];
    const toS = (x: number, y: number) => toScene(x, y, this.centre);
    const ground = (x: number, y: number) => this.groundHeight(x, y);
    const n = Math.floor(records.length / BUILDING_STRIDE);
    const finished: number[] = [];
    for (let i = 0; i < n; i++) {
      const rec = records.subarray(i * BUILDING_STRIDE, (i + 1) * BUILDING_STRIDE);
      // Seconds after today's midnight; the simulation sets the times.
      const start = ((rec[BUILT_DAY] - today) * 24 + rec[START_H]) * 3600;
      const end = start + rec[BUILD_H] * 3600;
      if (today < 0 || end <= 0) {
        finished.push(i);
        continue;
      }
      const site = new Site(rec, toS, ground);
      this.sites.push({ site, start, end: Math.max(end, start + 1) });
      this.scene.add(site.group);
    }
    const kept = new Float32Array(finished.length * BUILDING_STRIDE);
    finished.forEach((i, k) => kept.set(records.subarray(i * BUILDING_STRIDE, (i + 1) * BUILDING_STRIDE), k * BUILDING_STRIDE));
    this.buildings = buildBuildings(kept, toS, ground);
    this.scene.add(this.buildings);
    this.setTimeOfDay(this.clock);
  }

  private clock = 86400;

  /**
   * Lights the scene for `seconds` since midnight: the sun's place and
   * colour, the sky, and the city's lights after dark. Draws again only
   * when the light visibly changed.
   */
  setSkyTime(seconds: number) {
    const d = daylight(seconds);
    if (!this.sky.apply(d, this.sun, this.hemi, this.scene)) return;
    this.sun.position.set(d.key[0], d.key[1], d.key[2]).multiplyScalar(SUN_DISTANCE_M);
    this.fitShadows();
    this.invalidate();
  }

  /** Fits the shadow camera round the whole world as seen from the sun. */
  private fitShadows() {
    const sc = this.sun.shadow.camera;
    const look = new THREE.Matrix4().lookAt(this.sun.position, this.sun.target.position, new THREE.Vector3(0, 1, 0));
    const toLight = look.setPosition(this.sun.position).invert();
    const half = this.worldSize / 2 + 150;
    const box = new THREE.Box3();
    const p = new THREE.Vector3();
    for (const x of [-half, half]) for (const y of [-100, 600]) for (const z of [-half, half]) box.expandByPoint(p.set(x, y, z).applyMatrix4(toLight));
    sc.left = box.min.x;
    sc.right = box.max.x;
    sc.bottom = box.min.y;
    sc.top = box.max.y;
    // The camera looks down -z.
    sc.near = Math.max(1, -box.max.z - 50);
    sc.far = -box.min.z + 50;
    sc.updateProjectionMatrix();
  }

  /** Seconds since midnight: raises today's construction sites to match. */
  setTimeOfDay(seconds: number) {
    if (seconds !== this.clock && this.sites.length) this.invalidate();
    this.clock = seconds;
    for (const { site, start, end } of this.sites) {
      // The lot stays empty until the crew arrives.
      site.group.visible = seconds >= start;
      site.set((seconds - start) / (end - start));
    }
  }

}
/** How see-through a ghost of what a click would build is, and its tints: a placement that works, and one that does not. */
const GHOST_OPACITY = 0.8;
/** Ghosts draw after the city (transparent things go last, in this order) and before the flat previews (10 on). */
const GHOST_ORDER = 5;
const GHOST_TINT = 0x2ecc71;
const GHOST_BAD = 0xe74c3c;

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
/** One layer of a drawing preview: a ribbon, solid dots and flat rings, all in one colour. */
/** How high previews sit, m: on the street surface, level with its markings. */
const PREVIEW_LIFT_M = SURFACE_Y.mark;

export interface PreviewLayer {
  line?: [number, number][];
  /** More lines drawn as one with `line`: where they overlap they are shaded once. */
  paths?: [number, number][][];
  /** Ribbon width, metres. */
  width?: number;
  dots?: [number, number][];
  /** Dot radius, metres. */
  dot?: number;
  rings?: [number, number][];
  /** Ring outer radius, metres. */
  ring?: number;
  color: number;
  opacity?: number;
}

/** A station's colour before any line starts there. */
const STATION_COLOR: Record<TransitKind, number> = { bus: 0x2e86c1, tram: 0xc0392b, metro: 0x8e44ad };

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

interface Segment {
  ax: number;
  az: number;
  bx: number;
  bz: number;
  width: number;
  y: number;
}

/**
 * A flat strip per segment, with a colour attribute for recolouring. Each
 * strip is cut into pieces no longer than `step` metres, so that it bends
 * over hills when lifted.
 */
function ribbons(count: number, segment: (i: number) => Segment, step = Infinity): THREE.BufferGeometry {
  const pos: number[] = [];
  const index: number[] = [];
  for (let i = 0; i < count; i++) {
    const { ax, az, bx, bz, width, y } = segment(i);
    const len = Math.hypot(bx - ax, bz - az) || 1;
    const [dx, dz] = [(bx - ax) / len, (bz - az) / len];
    // Perpendicular, half width; extend ends so joints overlap.
    const [nx, nz] = [-dz * (width / 2), dx * (width / 2)];
    const ext = width / 2;
    const pieces = Math.max(1, Math.ceil((len + 2 * ext) / step));
    const first = pos.length / 3;
    for (let k = 0; k <= pieces; k++) {
      const t = -ext + ((len + 2 * ext) * k) / pieces;
      const [x, z] = [ax + dx * t, az + dz * t];
      pos.push(x + nx, y, z + nz, x - nx, y, z - nz);
    }
    for (let k = 0; k < pieces; k++) {
      const v = first + 2 * k;
      index.push(v, v + 3, v + 1, v, v + 2, v + 3);
    }
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute("position", new THREE.BufferAttribute(new Float32Array(pos), 3));
  geo.setAttribute("color", new THREE.BufferAttribute(new Float32Array(pos.length).fill(1), 3));
  geo.setIndex(index);
  geo.computeVertexNormals();
  return geo;
}
