// Build tools: draw streets, remove them, draw transit lines, undo.
// The editor only collects clicks and shows previews; the simulation
// decides how streets snap, split and join (crates/network/src/streetmap.rs).
import type { CityScene } from "./scene";
import { lineColor } from "./scene";
import type { DrawnLine, ToWorker } from "./protocol";

type Tool = "look" | "road" | "bulldoze" | "line";
type Point = [number, number];

/** Matches the simulation's snapping distance (streetmap::SNAP_M). */
const SNAP_M = 15;
/** How close a click must be to a node to make it a stop, metres. */
const STOP_PICK_M = 40;
const ROAD_COLOR = ["#d9cfb8", "#8a8f94", "#6c7176", "#4f5459"].map((c) => parseInt(c.slice(1), 16));
const ROAD_WIDTH = [4, 8, 14, 20];
const VEHICLE_NAMES = ["bus", "tram", "metro"];

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export class Editor {
  private tool: Tool = "look";
  private kind = 1;
  private vehicle = 1;
  /** Road being drawn: the last fixed point. */
  private start?: Point;
  /** Line being drawn: chosen stop nodes. */
  private stops: number[] = [];
  private cursor?: Point;
  private positions: Float32Array = new Float32Array();
  /** Nodes some street uses. */
  private used = new Uint8Array();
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
  ) {
    for (const b of document.querySelectorAll<HTMLButtonElement>("#tools button[data-tool]")) {
      b.onclick = () => this.choose(b);
    }
    $("undo").onclick = () => this.send({ type: "undo" });
    $("finish").onclick = () => this.finishLine();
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
        if (this.start || this.stops.length) this.cancel();
        else this.choose(document.querySelector<HTMLButtonElement>('#tools button[data-tool="look"]')!);
      } else if (e.key === "Enter" && this.tool === "line") {
        this.finishLine();
      }
    });
  }

  /** A new city: back to looking around. */
  reset() {
    this.cancel();
    this.choose(document.querySelector<HTMLButtonElement>('#tools button[data-tool="look"]')!);
  }

  setNetwork(positions: Float32Array, streets: Uint32Array, drawn: DrawnLine[], canUndo: boolean, editable: boolean) {
    this.positions = positions;
    this.used = new Uint8Array(positions.length / 2);
    for (let i = 0; i < streets.length; i += 4) {
      if (streets[i + 2] === 4) continue; // removed
      this.used[streets[i]] = 1;
      this.used[streets[i + 1]] = 1;
    }
    this.editable = editable;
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
          : touch
            ? this.start
              ? "Tap the next point, or Stop. Two fingers move the map."
              : "Tap to start a street. Two fingers move the map."
            : this.start
              ? "Click to place the next point. Right-click or Esc to stop. Right-drag or WASD moves the map."
              : "Click to start a street. Right-drag or WASD moves the map.";
        break;
      case "bulldoze":
        h.textContent = "Click a street to remove it.";
        break;
      case "line":
        h.textContent = this.stops.length
          ? `${this.stops.length} stop${this.stops.length > 1 ? "s" : ""}. Click more stops, then Finish line (Enter).`
          : this.vehicle === 2
            ? "Click street corners for stations. Metro runs underground in straight lines."
            : "Click street corners for stops. Vehicles follow the streets between them.";
        break;
    }
    $("finish").hidden = !(this.tool === "line" && this.stops.length >= 2);
    $("stop-road").hidden = !(this.tool === "road" && this.start);
  }

  private cancel() {
    this.start = undefined;
    this.stops = [];
    this.view.setPreview([], [], 0, 0);
    this.hint();
  }

  /** The point a click means: a nearby node, else the snapped grid point. */
  private snapPoint(p: Point): Point {
    const n = this.nearestNode(p, SNAP_M);
    if (n >= 0) return [this.positions[2 * n], this.positions[2 * n + 1]];
    const grid = Number(($("snap") as HTMLSelectElement).value);
    if (!grid) return p;
    return [Math.round(p[0] / grid) * grid, Math.round(p[1] / grid) * grid];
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
        const q = this.snapPoint(p);
        if (this.start && this.send({ type: "draw", from: this.start, to: q, kind: this.kind })) {
          this.start = q; // keep going from here
        } else if (!this.start) {
          this.start = q;
        }
        break;
      }
      case "bulldoze": {
        const street = this.view.pickStreet(x, y);
        if (street) this.send({ type: "street", a: street[0], b: street[1], kind: 4 });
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
    if (this.tool === "road" && this.start && this.cursor) {
      const end = this.snapPoint(this.cursor);
      this.view.setPreview([this.start, end], [this.start, end], ROAD_COLOR[this.kind], ROAD_WIDTH[this.kind]);
    } else if (this.tool === "line" && this.stops.length) {
      const pts = this.stops.map((n) => this.node(n));
      const hover = this.cursor ? this.nearestNode(this.cursor, STOP_PICK_M) : -1;
      const trail: Point[] = hover >= 0 ? [...pts, this.node(hover)] : pts;
      this.view.setPreview(trail, pts, lineColor(`x ${10 + this.vehicle}`, VEHICLE_NAMES[this.vehicle]), 5);
    } else if (this.tool === "road" && this.cursor && this.editable) {
      this.view.setPreview([], [this.snapPoint(this.cursor)], ROAD_COLOR[this.kind], 6);
    } else if (this.tool === "line" && this.cursor) {
      const hover = this.nearestNode(this.cursor, STOP_PICK_M);
      this.view.setPreview([], hover >= 0 ? [this.node(hover)] : [], lineColor("x 0", VEHICLE_NAMES[this.vehicle]), 5);
    } else {
      this.view.setPreview([], [], 0, 0);
    }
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
