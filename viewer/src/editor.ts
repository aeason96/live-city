// Build tools: draw streets (straight, curved, freeform or circles),
// remove them, draw transit lines, undo. The editor only collects clicks,
// snaps them to guides and shows previews; the simulation decides how
// streets snap, split and join (crates/network/src/streetmap.rs) and where
// a curve's nodes go (crates/network/src/curve.rs).
import type { CityScene } from "./scene";
import { lineColor } from "./scene";
import type { DrawnLine, ToWorker } from "./protocol";
import { bend, circle, dist, freeform, length, project, type Point } from "./curves";

type Tool = "look" | "road" | "bulldoze" | "line" | "signal";
/** How a road is drawn: matches the simulation's SHAPE_* constants by index. */
const SHAPES = ["straight", "curve", "freeform", "circle"] as const;
type RoadShape = (typeof SHAPES)[number];

/** Matches the simulation's snapping distance (streetmap::SNAP_M). */
const SNAP_M = 15;
/** How close a click must be to a node to make it a stop, metres. */
const STOP_PICK_M = 40;
/** How close a click must be to a junction to switch its lights, metres. */
const JUNCTION_PICK_M = 40;
/** Hover marks for the lights tool: a junction with lights, and one without. */
const LIGHTS_ON_COLOR = 0x2ecc71;
const LIGHTS_OFF_COLOR = 0x95a5a6;
const ROAD_COLOR = ["#d9cfb8", "#8a8f94", "#6c7176", "#4f5459"].map((c) => parseInt(c.slice(1), 16));
const ROAD_WIDTH = [4, 8, 14, 20];
const VEHICLE_NAMES = ["bus", "tram", "metro"];
/** Angle guides: directions snap to this step, degrees. */
const ANGLE_STEP = 15;
/** Circle radii the simulation accepts (curve::MIN_RADIUS_M, MAX_RADIUS_M). */
const MIN_RADIUS = 10;
const MAX_RADIUS = 2000;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export class Editor {
  private tool: Tool = "look";
  private kind = 1;
  private vehicle = 1;
  private shape: RoadShape = "straight";
  /**
   * Points of the road being drawn so far: the start (straight); the start
   * and then the bend point (curve); every point (freeform); the centre
   * (circle).
   */
  private pts: Point[] = [];
  /** A curve continuing from the last one leaves in this direction, so the two join smoothly. */
  private tangent?: Point;
  /** Line being drawn: chosen stop nodes. */
  private stops: number[] = [];
  /** The way the simulation says the line being drawn runs, by stops key. */
  private routed = { key: "", path: [] as number[] };
  /** Key of the last way asked for. */
  private asked = "";
  private cursor?: Point;
  private positions: Float32Array = new Float32Array();
  /** [a, b, kind, edge] per street, as the simulation reports them. */
  private streets: Uint32Array = new Uint32Array();
  /** Nodes some street uses. */
  private used = new Uint8Array();
  /** Junctions (three or more streets meet) and those with traffic lights. */
  private junction = new Uint8Array();
  private lit = new Set<number>();
  private editable = false;
  private downAt?: Point;
  /** Pointers down on the map now, and whether this gesture used two. */
  private pointers = new Set<number>();
  private multiTouch = false;

  constructor(
    private view: CityScene,
    canvas: HTMLCanvasElement,
    /** Sends an edit; false if the simulation is busy. */
    private send: (m: ToWorker) => boolean,
    /** Sends a question that changes nothing, such as a line's way. */
    private ask: (m: ToWorker) => void = () => {},
  ) {
    for (const b of document.querySelectorAll<HTMLButtonElement>("#tools button[data-tool]")) {
      b.onclick = () => this.choose(b);
    }
    $("undo").onclick = () => this.send({ type: "undo" });
    $("finish").onclick = () => (this.tool === "line" ? this.finishLine() : this.finishFreeform());
    for (const b of document.querySelectorAll<HTMLButtonElement>("#shape-box button[data-shape]")) {
      b.onclick = () => this.chooseShape(b.dataset.shape as RoadShape);
    }
    $("angles").onchange = () => this.showPreview();
    $("stop-road").onclick = () => this.cancel();
    canvas.addEventListener("pointerdown", (e) => {
      this.pointers.add(e.pointerId);
      if (this.pointers.size > 1) this.multiTouch = true;
      this.downAt = [e.clientX, e.clientY];
    });
    const lift = (e: PointerEvent) => {
      this.pointers.delete(e.pointerId);
      const multi = this.multiTouch;
      if (this.pointers.size === 0) this.multiTouch = false;
      return multi;
    };
    canvas.addEventListener("pointercancel", (e) => {
      lift(e);
      this.downAt = undefined;
    });
    canvas.addEventListener("pointerup", (e) => {
      // A click or tap, not the end of a drag or a two-finger gesture.
      const multi = lift(e);
      const d = this.downAt;
      this.downAt = undefined;
      if (multi || !d || Math.hypot(e.clientX - d[0], e.clientY - d[1]) > (e.pointerType === "touch" ? 12 : 5)) return;
      if (e.button === 2) this.cancel();
      else if (e.button === 0) this.click(e.clientX, e.clientY);
    });
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("pointermove", (e) => {
      // Touch has no hover: the preview follows taps only.
      if (e.pointerType === "touch") return;
      this.cursor = this.view.groundPoint(e.clientX, e.clientY);
      this.showPreview();
    });
    window.addEventListener("keydown", (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        this.send({ type: "undo" });
      } else if (e.key === "Escape") {
        if (this.pts.length || this.stops.length) this.cancel();
        else this.choose(document.querySelector<HTMLButtonElement>('#tools button[data-tool="look"]')!);
      } else if (e.key === "Enter" && this.tool === "line") {
        this.finishLine();
      } else if (e.key === "Enter" && this.tool === "road") {
        this.finishFreeform();
      } else if (this.tool === "road" && this.editable && !e.ctrlKey && !e.metaKey && !e.altKey) {
        // 1-4 pick the road shape, as on the shape buttons.
        const i = ["1", "2", "3", "4"].indexOf(e.key);
        if (i >= 0 && !(e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement)) {
          this.chooseShape(SHAPES[i]);
        }
      }
    });
  }

  /** A new city: back to looking around. */
  reset() {
    this.cancel();
    this.choose(document.querySelector<HTMLButtonElement>('#tools button[data-tool="look"]')!);
  }

  setNetwork(
    positions: Float32Array,
    streets: Uint32Array,
    drawn: DrawnLine[],
    canUndo: boolean,
    editable: boolean,
    signals: Uint32Array = new Uint32Array(),
  ) {
    this.positions = positions;
    this.streets = streets;
    this.used = new Uint8Array(positions.length / 2);
    const neighbours = new Map<number, Set<number>>();
    for (let i = 0; i < streets.length; i += 4) {
      if (streets[i + 2] === 4) continue; // removed
      const [a, b] = [streets[i], streets[i + 1]];
      this.used[a] = 1;
      this.used[b] = 1;
      for (const [x, y] of [[a, b], [b, a]]) {
        const set = neighbours.get(x) ?? new Set<number>();
        set.add(y);
        neighbours.set(x, set);
      }
    }
    this.junction = new Uint8Array(positions.length / 2);
    for (const [n, set] of neighbours) if (set.size >= 3) this.junction[n] = 1;
    this.lit = new Set<number>();
    for (let i = 0; i < signals.length; i += 3) this.lit.add(signals[i]);
    this.editable = editable;
    $("shape-box").hidden = !(this.tool === "road" && editable);
    ($("undo") as HTMLButtonElement).disabled = !canUndo;
    for (const b of document.querySelectorAll<HTMLButtonElement>('#tools button[data-tool="road"], #tools button[data-tool="line"]')) {
      b.disabled = !editable && !(b.dataset.tool === "road");
    }
    this.showLines(drawn);
    this.showPreview();
  }

  private choose(b: HTMLButtonElement) {
    this.cancel();
    this.tool = b.dataset.tool as Tool;
    if (b.dataset.kind) this.kind = Number(b.dataset.kind);
    if (b.dataset.vehicle) this.vehicle = Number(b.dataset.vehicle);
    for (const x of document.querySelectorAll("#tools button[data-tool]")) x.classList.toggle("active", x === b);
    document.body.classList.toggle("building", this.tool !== "look");
    this.view.setBuilding(this.tool !== "look");
    $("snap-box").hidden = this.tool !== "road";
    this.view.showGrid(this.tool === "road");
    $("shape-box").hidden = !(this.tool === "road" && this.editable);
    $("headway-box").hidden = this.tool !== "line";
    this.hint();
  }

  private hint() {
    const h = $("hint");
    const touch = matchMedia("(pointer: coarse)").matches;
    const editableHint = "Drawing new streets needs a blank map: press New blank map.";
    switch (this.tool) {
      case "look":
        h.textContent = touch
          ? "Drag to move, pinch to zoom, drag with two fingers to turn."
          : "Drag or WASD to move, Q/E or middle-drag to turn, scroll or R/F to zoom.";
        break;
      case "road":
        h.textContent = !this.editable
          ? "Click a street to rebuild it as this kind. " + editableHint
          : this.roadHint(touch);
        break;
      case "bulldoze":
        h.textContent = "Click a street to remove it.";
        break;
      case "signal":
        h.textContent = `${touch ? "Tap" : "Click"} a junction to switch its traffic lights on or off. ${this.lit.size} junctions have lights; by default every junction on an avenue does.`;
        break;
      case "line":
        h.textContent = this.stops.length
          ? `${this.stops.length} stop${this.stops.length > 1 ? "s" : ""}. Click more stops, then Finish line (Enter).`
          : this.vehicle === 2
            ? "Click street corners for stations. Metro runs underground in straight lines."
            : "Click street corners for stops. Vehicles follow the streets between them.";
        break;
    }
    const buildFree = this.tool === "road" && this.shape === "freeform" && this.pts.length >= 2;
    $("finish").hidden = !((this.tool === "line" && this.stops.length >= 2) || buildFree);
    $("finish").textContent = this.tool === "line" ? "Finish line" : "Build road";
    $("stop-road").hidden = !(this.tool === "road" && this.pts.length);
    this.showMeasure();
  }

  /** What to do next with the road tool, for the shape and stage. */
  private roadHint(touch: boolean): string {
    const click = touch ? "Tap" : "Click";
    const stop = touch ? "Stop cancels." : "Esc cancels.";
    const move = touch ? "Two fingers move the map." : "Right-drag or WASD moves the map.";
    const n = this.pts.length;
    switch (this.shape) {
      case "straight":
        return n ? `${click} the next point. ${stop} ${move}` : `${click} to start a straight street. ${move}`;
      case "curve":
        if (n === 0) return `${click} where the curve starts. ${move}`;
        if (n === 1)
          return this.tangent
            ? `${click} how far the curve runs on before bending (it carries on smoothly). ${stop}`
            : `${click} the bend point: the curve heads for it. ${stop}`;
        return `${click} where the curve ends. ${stop}`;
      case "freeform":
        return n === 0
          ? `${click} points along the road; it bends smoothly through each. ${move}`
          : `${click} more points. ${click} the last point again or press ${touch ? "Build road" : "Enter"} to build. ${stop}`;
      case "circle":
        return n ? `${click} to set the radius. ${stop}` : `${click} the centre of a ring road. ${move}`;
    }
  }

  private chooseShape(shape: RoadShape) {
    this.shape = shape;
    for (const b of document.querySelectorAll<HTMLButtonElement>("#shape-box button[data-shape]")) {
      b.classList.toggle("active", b.dataset.shape === shape);
    }
    this.cancel();
  }

  private cancel() {
    this.pts = [];
    this.tangent = undefined;
    this.stops = [];
    this.view.setPreview([], [], 0, 0);
    this.hint();
  }

  private grid(): number {
    return Number(($("snap") as HTMLSelectElement).value);
  }

  /**
   * The point a click means, in order: a nearby junction or street end;
   * else the nearest point on a nearby street (a T-junction); else, going
   * on from `from` with angle guides on, a point at a whole multiple of
   * 15 degrees (measured from the street at `from`, if any) and a whole
   * grid step away; else the snapped grid point.
   */
  private snapPoint(p: Point, from?: Point): Point {
    const n = this.nearestNode(p, SNAP_M);
    if (n >= 0) return this.node(n);
    const onStreet = this.nearestOnStreet(p, SNAP_M);
    if (onStreet) return onStreet;
    const grid = this.grid();
    if (from && ($("angles") as HTMLInputElement).checked && dist(p, from) > 1) {
      const base = this.baseAngle(from);
      const step = (ANGLE_STEP * Math.PI) / 180;
      const a = base + Math.round((Math.atan2(p[1] - from[1], p[0] - from[0]) - base) / step) * step;
      const unit = grid || 1;
      const len = Math.max(unit, Math.round(dist(p, from) / unit) * unit);
      return [from[0] + len * Math.cos(a), from[1] + len * Math.sin(a)];
    }
    if (!grid) return p;
    return [Math.round(p[0] / grid) * grid, Math.round(p[1] / grid) * grid];
  }

  /** Direction the angle guides start from at `p`: the first street there, else east. */
  private baseAngle(p: Point): number {
    const n = this.nearestNode(p, 0.5);
    if (n < 0) return 0;
    for (let i = 0; i < this.streets.length; i += 4) {
      const [a, b] = [this.streets[i], this.streets[i + 1]];
      if (this.streets[i + 2] === 4 || (a !== n && b !== n)) continue;
      const [q, r] = [this.node(a), this.node(b)];
      return Math.atan2(r[1] - q[1], r[0] - q[0]);
    }
    return 0;
  }

  private nearestOnStreet(p: Point, radius: number): Point | undefined {
    let best: Point | undefined;
    let bestD = radius;
    for (let i = 0; i < this.streets.length; i += 4) {
      if (this.streets[i + 2] === 4) continue;
      const [q, d] = project(p, this.node(this.streets[i]), this.node(this.streets[i + 1]));
      if (d <= bestD) {
        bestD = d;
        best = q;
      }
    }
    return best;
  }

  /** A circle's radius for a point the cursor is on: through a nearby node, else whole metres in grid steps of up to 5 m. */
  private radius(centre: Point, p: Point): number {
    const n = this.nearestNode(p, SNAP_M);
    const r = n >= 0 ? dist(centre, this.node(n)) : Math.round(dist(centre, p) / Math.min(5, this.grid() || 1)) * Math.min(5, this.grid() || 1);
    return Math.min(MAX_RADIUS, Math.max(MIN_RADIUS, r));
  }

  /** The bend point of a curve continuing smoothly: on the ray along the last curve's end. */
  private onTangent(from: Point, p: Point): Point {
    const t = this.tangent!;
    const along = Math.max(5, (p[0] - from[0]) * t[0] + (p[1] - from[1]) * t[1]);
    return [from[0] + t[0] * along, from[1] + t[1] * along];
  }

  /** Where the next click would go, for the current shape and stage. */
  private target(p: Point): Point {
    const n = this.pts.length;
    if (this.shape === "curve" && n === 1 && this.tangent) return this.onTangent(this.pts[0], p);
    if (this.shape === "circle" && n === 1) {
      const c = this.pts[0];
      const r = this.radius(c, p);
      const d = Math.max(dist(c, p), 1e-6);
      return [c[0] + ((p[0] - c[0]) * r) / d, c[1] + ((p[1] - c[1]) * r) / d];
    }
    return this.snapPoint(p, n ? this.pts[n - 1] : undefined);
  }

  /** The road the preview shows if the next click lands on `q`. */
  private trace(q?: Point): Point[] {
    const pts = q ? [...this.pts, q] : this.pts;
    switch (this.shape) {
      case "straight":
        return pts.slice(-2);
      case "curve":
        return pts.length === 3 ? bend(pts[0], pts[1], pts[2]) : pts;
      case "freeform":
        return freeform(pts);
      case "circle":
        return pts.length === 2 ? circle(pts[0], dist(pts[0], pts[1])) : [];
    }
  }

  /** Sends a road to the simulation; false if it was busy. */
  private build(shape: RoadShape, points: number[]): boolean {
    return this.send({ type: "drawShape", shape: SHAPES.indexOf(shape), points, kind: this.kind });
  }

  private finishFreeform() {
    if (this.shape !== "freeform" || this.pts.length < 2) return;
    if (this.build("freeform", this.pts.flat())) {
      this.pts = [];
      this.hint();
      this.showPreview();
    }
  }

  private nearestNode(p: Point, radius: number): number {
    let best = -1;
    let bestD = radius;
    for (let i = 0; i < this.used.length; i++) {
      if (!this.used[i]) continue;
      const d = Math.hypot(this.positions[2 * i] - p[0], this.positions[2 * i + 1] - p[1]);
      if (d <= bestD) {
        bestD = d;
        best = i;
      }
    }
    return best;
  }

  /** The junction nearest `p` within reach, or -1. */
  private nearestJunction(p: Point): number {
    let best = -1;
    let bestD = JUNCTION_PICK_M;
    for (let i = 0; i < this.junction.length; i++) {
      if (!this.junction[i]) continue;
      const d = Math.hypot(this.positions[2 * i] - p[0], this.positions[2 * i + 1] - p[1]);
      if (d <= bestD) {
        bestD = d;
        best = i;
      }
    }
    return best;
  }

  private node(n: number): Point {
    return [this.positions[2 * n], this.positions[2 * n + 1]];
  }

  private click(x: number, y: number) {
    const p = this.view.groundPoint(x, y);
    if (!p) return;
    switch (this.tool) {
      case "road": {
        if (!this.editable) {
          const street = this.view.pickStreet(x, y);
          if (street) this.send({ type: "street", a: street[0], b: street[1], kind: this.kind });
          return;
        }
        this.clickRoad(this.target(p));
        break;
      }
      case "bulldoze": {
        const street = this.view.pickStreet(x, y);
        if (street) this.send({ type: "street", a: street[0], b: street[1], kind: 4 });
        break;
      }
      case "signal": {
        const n = this.nearestJunction(p);
        if (n >= 0) this.send({ type: "signal", node: n });
        break;
      }
      case "line": {
        const n = this.nearestNode(p, STOP_PICK_M);
        if (n < 0) return;
        if (this.stops[this.stops.length - 1] === n) return;
        this.stops.push(n);
        break;
      }
      default:
        return;
    }
    this.hint();
    this.showPreview();
  }

  private clickRoad(q: Point) {
    const n = this.pts.length;
    if (n === 0) {
      this.pts = [q];
      this.tangent = undefined;
      return;
    }
    const last = this.pts[n - 1];
    switch (this.shape) {
      case "straight":
        // Keep going from the end of each street.
        if (dist(q, last) > 1 && this.build("straight", [...last, ...q])) this.pts = [q];
        break;
      case "curve":
        if (n === 1) {
          if (dist(q, last) > 1) this.pts.push(q);
        } else if (dist(q, this.pts[0]) > 1 && this.build("curve", [...this.pts[0], ...this.pts[1], ...q])) {
          // The next curve leaves the way this one arrives.
          const c = this.pts[1];
          const d = Math.max(dist(c, q), 1e-6);
          this.tangent = [(q[0] - c[0]) / d, (q[1] - c[1]) / d];
          this.pts = [q];
        }
        break;
      case "freeform":
        if (n >= 2 && dist(q, last) < SNAP_M) this.finishFreeform();
        else if (dist(q, last) > 1) this.pts.push(q);
        break;
      case "circle": {
        const c = this.pts[0];
        if (this.build("circle", [c[0], c[1], dist(c, q)])) this.pts = [];
        break;
      }
    }
  }

  /** Length (and radius or angle) of the road being drawn, beside the hint. */
  private showMeasure() {
    const m = $("measure");
    m.textContent = "";
    if (this.tool !== "road" || !this.editable || !this.pts.length || !this.cursor) return;
    const q = this.target(this.cursor);
    const road = this.trace(q);
    const parts: string[] = [];
    if (this.shape === "circle") {
      const r = dist(this.pts[0], q);
      parts.push(`radius ${Math.round(r)} m`, `${Math.round(2 * Math.PI * r)} m round`);
    } else if (road.length >= 2) {
      parts.push(`${Math.round(length(road))} m`);
      const [a, b] = [road[road.length - 2], road[road.length - 1]];
      const deg = ((Math.atan2(b[1] - a[1], b[0] - a[0]) * 180) / Math.PI + 360) % 360;
      if (this.shape === "straight") parts.push(`${Math.round(deg)}°`);
    }
    m.textContent = parts.join(" · ");
  }

  private finishLine() {
    if (this.stops.length < 2) return;
    const headway = Number(($("headway") as HTMLSelectElement).value);
    if (this.send({ type: "addLine", vehicle: this.vehicle, stops: this.stops, headway })) {
      this.stops = [];
      this.hint();
      this.showPreview();
    }
  }

  private showPreview() {
    if (this.tool === "road" && this.pts.length) {
      const q = this.cursor ? this.target(this.cursor) : undefined;
      const dots = q ? [...this.pts, q] : this.pts;
      this.view.setPreview(this.trace(q), dots, ROAD_COLOR[this.kind], ROAD_WIDTH[this.kind]);
      this.showMeasure();
    } else if (this.tool === "line" && this.stops.length) {
      const pts = this.stops.map((n) => this.node(n));
      const hover = this.cursor ? this.nearestNode(this.cursor, STOP_PICK_M) : -1;
      const way = hover >= 0 && hover !== this.stops[this.stops.length - 1] ? [...this.stops, hover] : this.stops;
      this.view.setPreview(this.wayOf(way), pts, lineColor(`x ${10 + this.vehicle}`, VEHICLE_NAMES[this.vehicle]), 5);
    } else if (this.tool === "road" && this.cursor && this.editable) {
      this.view.setPreview([], [this.snapPoint(this.cursor)], ROAD_COLOR[this.kind], 6);
    } else if (this.tool === "signal" && this.cursor) {
      const n = this.nearestJunction(this.cursor);
      const on = this.lit.has(n);
      this.view.setPreview([], n >= 0 ? [this.node(n)] : [], on ? LIGHTS_ON_COLOR : LIGHTS_OFF_COLOR, 10);
    } else if (this.tool === "line" && this.cursor) {
      const hover = this.nearestNode(this.cursor, STOP_PICK_M);
      this.view.setPreview([], hover >= 0 ? [this.node(hover)] : [], lineColor("x 0", VEHICLE_NAMES[this.vehicle]), 5);
    } else {
      this.view.setPreview([], [], 0, 0);
    }
  }

  /**
   * The preview of a line through `stops`: along the streets, as the
   * simulation routes it once it has answered; straight until then. Empty
   * if no vehicle of this kind can run it.
   */
  private wayOf(stops: number[]): Point[] {
    if (stops.length < 2) return stops.map((n) => this.node(n));
    const key = `${this.vehicle}:${stops.join(",")}`;
    if (this.routed.key === key) return this.routed.path.map((n) => this.node(n));
    if (this.asked !== key) {
      this.asked = key;
      this.ask({ type: "linePath", vehicle: this.vehicle, stops, key });
    }
    return stops.map((n) => this.node(n));
  }

  /** The simulation's answer to a `linePath` question. */
  routePreview(key: string, path: number[]) {
    this.routed = { key, path };
    if (this.tool === "line" && this.stops.length) this.showPreview();
  }

  private showLines(drawn: DrawnLine[]) {
    const list = $("line-list");
    list.textContent = "";
    if (!drawn.length) {
      const li = document.createElement("li");
      li.className = "empty";
      li.textContent = this.editable ? "No lines yet. Pick Tram, Bus or Metro line below." : "The demo town's lines are fixed.";
      list.appendChild(li);
      return;
    }
    drawn.forEach((line, i) => {
      const li = document.createElement("li");
      const swatch = document.createElement("i");
      swatch.style.background = `#${lineColor(line.name, line.vehicle).toString(16).padStart(6, "0")}`;
      const label = document.createElement("span");
      label.textContent = `${line.name}: ${line.stops.length} stops, every ${line.headway_min} min`;
      const remove = document.createElement("button");
      remove.textContent = "✕";
      remove.title = `Remove ${line.name}`;
      remove.onclick = () => this.send({ type: "removeLine", index: i });
      li.append(swatch, label, remove);
      list.appendChild(li);
    });
  }
}
