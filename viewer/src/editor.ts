// Build tools: draw streets (straight, curved, freeform or circles),
// remove them, draw transit lines, undo. The editor only collects clicks
// and drags, snaps them to guides and shows previews; the simulation
// decides how streets snap, split and join (crates/network/src/streetmap.rs)
// and where a curve's nodes go (crates/network/src/curve.rs).
//
// Feedback, so it is always clear what a click did: a ghost of the road
// follows the cursor; a ring under the cursor says what it will snap to
// (green: joins a street or junction; blue: on an angle guide, which is
// drawn; white: free or grid); every placed point stays marked; a road
// that cannot be built turns red and says why; a road sent to the
// simulation stays as a grey ghost until it is built, and edits made while
// the simulation is busy wait their turn instead of being lost. Tools that
// put one thing somewhere (a park, a school, a station, a stop, traffic
// lights) show a see-through model of it where it would stand, red where
// the click would not build it (or would take it down).
import type { CityScene, PreviewLayer } from "./scene";
import { lineColor } from "./scene";
import type { DrawnLine, Station, ToWorker } from "./protocol";
import { bend, circle, dist, freeform, length, project, type Point } from "./curves";
import { PARK_STRIDE } from "./parks";
import { inQuad, lotAt } from "./placement";
import type { TransitKind } from "./stations";

type Tool = "look" | "inspect" | "road" | "bulldoze" | "line" | "signal" | "park" | "unpark" | "public";
/** How a road is drawn: matches the simulation's SHAPE_* constants by index. */
const SHAPES = ["straight", "curve", "freeform", "circle"] as const;
type RoadShape = (typeof SHAPES)[number];
/** What a point snapped to. */
type SnapKind = "node" | "street" | "guide" | "grid" | "free";
interface Snap {
  p: Point;
  how: SnapKind;
  /** For an angle guide: the guide's start and direction. */
  guide?: [Point, Point];
  /** For a street: the street joined, as its end nodes and kind. */
  street?: [number, number, number];
}

/** Matches the simulation's snapping distance (streetmap::SNAP_M). */
const SNAP_M = 15;
/** How close a click must be to a node to make it a stop, metres. */
const STOP_PICK_M = 40;
/** How close a click must be to a junction to switch its lights, metres. */
const JUNCTION_PICK_M = 40;
/** Hover mark for the lights tool: lights going up. */
const LIGHTS_ON_COLOR = 0x2ecc71;
const ROAD_COLOR = ["#d9cfb8", "#8a8f94", "#6c7176", "#4f5459", "#000000", "#8f8a80"].map((c) => parseInt(c.slice(1), 16));
const ROAD_WIDTH = [4, 8, 14, 20, 0, 4];
const VEHICLE_NAMES = ["bus", "tram", "metro"];
const STATION_NAMES = ["bus station", "tram station", "subway station"];
/** Why a station could not go where it was clicked. */
const STATION_FAIL = [
  "No room for a bus station there: it needs about 50 m of straight street buses drive on, clear of junctions, other streets and stations.",
  "No room for a tram station there: it needs about 55 m of straight street with room for track (not an expressway), clear of junctions, other streets and stations.",
  "No room for a subway station there: it needs about 35 m of straight street, clear of junctions, other streets and stations.",
];
/** How near a click must be to a station to pick it, m. */
const STATION_PICK_M = 30;
const JOIN_COLOR = 0x27ae60;
const GUIDE_COLOR = 0x3498db;
const FREE_COLOR = 0xffffff;
const BAD_COLOR = 0xe74c3c;
/** A lot where a click would replace what stands (it asks for a second click first). */
const REPLACE_COLOR = 0xf39c12;
const PENDING_COLOR = 0x9aa0a6;
/** Angle guides: directions near a multiple of this step snap to it, degrees. */
const ANGLE_STEP = 15;
/** How close (degrees) a direction must be to a guide to snap to it. */
const ANGLE_PULL = 4;
/** Outline of the lot the inspector is showing. */
const LOT_COLOR = 0xffd166;
/** Circle radii the simulation accepts (curve::MIN_RADIUS_M, MAX_RADIUS_M). */
const MIN_RADIUS = 10;
const MAX_RADIUS = 2000;
/** Shortest road worth building, metres (both ends would snap together). */
const MIN_ROAD = 2;
/** Width of a park stroke's preview: about what the brush paints off the lots, metres. */
const PARK_STROKE_M = 16;
/** A drag paints a freeform road with a point this often, metres. */
const PAINT_STEP_M = 45;
/** What the public-building tool builds, by the numbers `Sim.public_at` uses. */
const PUBLIC_NAMES = ["", "park", "school", "library", "clinic", "high school", "college"];
/** A drag with the park tool sends the lot under the cursor this often, metres: about a third of a lot's width. */
const PARK_PAINT_STEP_M = 5;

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
  /** Stations placed so far; lines start at one. */
  private stations: Station[] = [];
  /** The way the simulation says the line being drawn runs, by stops key. */
  private routed = { key: "", path: [] as number[] };
  /** Key of the last way asked for. */
  private asked = "";
  private cursor?: Point;
  /** Screen position of the cursor, for picking streets. */
  private screen?: Point;
  private positions: Float32Array = new Float32Array();
  /** [a, b, kind, edge] per street, as the simulation reports them. */
  private streets: Uint32Array = new Uint32Array();
  /** Nodes some street uses. */
  private used = new Uint8Array();
  /** Junctions (three or more streets meet) and those with traffic lights. */
  private junction = new Uint8Array();
  private lit = new Set<number>();
  private editable = false;
  private canUndo = false;
  /**
   * Edits sent to the simulation and not yet back, oldest first: the road
   * each builds (empty for other edits), and what to say if it changes
   * nothing.
   */
  private pending: { road: Point[]; fail: string }[] = [];
  /** A message that replaces the hint for a moment: what just happened. */
  private note?: { text: string; bad: boolean };
  private noteTimer = 0;

  /** The pointer gesture under way. */
  private pointers = new Set<number>();
  private multiTouch = false;
  /** When the gesture started and when the last two-finger gesture ended, ms. */
  private downTime = 0;
  private multiEnded = -Infinity;
  /** A finger tap waiting to be placed, in case a second finger lands. */
  private tapTimer = 0;
  /** How many points the road had before the drag began, to go back to if the drag is dropped. */
  private dragBase = 0;
  private downAt?: Point;
  private downGround?: Point;
  private dragging = false;
  /** The drag itself started the road, so letting go finishes it. */
  private dragStarted = false;
  /** Corners of the lot the inspector is showing, metres; empty for none. */
  private lot: Point[] = [];
  /** The city's parks: 8 floats per park, its lot's corners (see `Sim.parks`). */
  private parks: Float32Array<ArrayBufferLike> = new Float32Array();
  /** While painting parks with a drag: whether lots become parks (or stop being parks), and where a lot was last sent. */
  private paint?: { on: boolean; last: Point; points: Point[] };
  /**
   * The lot a click with the park or a public tool would take something
   * down on, after the first click there: the next click on it replaces
   * what stands there. Its corners, as a key.
   */
  private armed = "";
  /** A park click is waiting for its answer, to say if there was no lot. */
  private parkClick = false;
  /** What the public-building tool puts up: 2 school, 3 library, 4 clinic, 5 high school, 6 college (as `Sim.public_at`). */
  private publicKind = 2;
  /** The last answer about where a station would stand, and the question last asked (see `siteFor`). */
  private site = { key: "", data: [] as number[], vehicle: -1, net: -1 };
  private siteAsked = "";
  /** Counts network changes, so answers about older streets are dropped. */
  private netVersion = 0;
  /** The city's lots (see `Sim.lots`) and how it builds on them (`Sim.public_forms`). */
  private lots: Float32Array<ArrayBufferLike> = new Float32Array();
  private forms: number[] = [];

  constructor(
    private view: CityScene,
    canvas: HTMLCanvasElement,
    /** Sends an edit. The page queues it if the simulation is busy. */
    private send: (m: ToWorker) => void,
    /** Sends a question that changes nothing, such as a line's way. */
    private ask: (m: ToWorker) => void = () => {},
  ) {
    for (const b of document.querySelectorAll<HTMLButtonElement>("#tools button[data-tool]")) {
      b.onclick = () => this.choose(b);
    }
    $("undo").onclick = () => this.undo();
    $("finish").onclick = () => (this.tool === "line" ? this.finishLine() : this.finishFreeform());
    for (const b of document.querySelectorAll<HTMLButtonElement>("#shape-box button[data-shape]")) {
      b.onclick = () => this.chooseShape(b.dataset.shape as RoadShape);
    }
    $("angles").onchange = () => this.showPreview();
    $("snap").onchange = () => this.showPreview();
    $("stop-road").onclick = () => this.cancel();
    // Markers keep their size on screen as the view zooms.
    view.controls.addEventListener("change", () => {
      if (this.tool !== "look") this.showPreview();
    });

    canvas.addEventListener("pointerdown", (e) => {
      // Another finger landing right after a tap means both were one
      // two-finger touch: neither is a tap.
      const tapWaiting = this.tapTimer !== 0;
      clearTimeout(this.tapTimer);
      this.tapTimer = 0;
      this.pointers.add(e.pointerId);
      this.downTime = e.timeStamp;
      if (this.pointers.size > 1 || (tapWaiting && e.pointerType === "touch")) {
        // Two fingers move the map: drop the gesture.
        this.multiTouch = true;
        this.endDrag(false);
      }
      this.downAt = [e.clientX, e.clientY];
      this.downGround = e.button === 0 ? this.view.groundPoint(e.clientX, e.clientY) : undefined;
      this.dragging = false;
      this.dragStarted = false;
    });
    const lift = (e: PointerEvent) => {
      this.pointers.delete(e.pointerId);
      const multi = this.multiTouch;
      if (this.pointers.size === 0 && multi) {
        this.multiTouch = false;
        this.multiEnded = e.timeStamp;
      }
      return multi;
    };
    canvas.addEventListener("pointercancel", (e) => {
      lift(e);
      this.endDrag(false);
      this.downAt = undefined;
    });
    canvas.addEventListener("pointerup", (e) => {
      const multi = lift(e);
      const d = this.downAt;
      this.downAt = undefined;
      if (multi || !d) return;
      if (this.dragging) {
        this.moveCursor(e.clientX, e.clientY);
        this.endDrag(true);
        return;
      }
      const moved = Math.hypot(e.clientX - d[0], e.clientY - d[1]);
      let at: Point | undefined;
      if (e.button === 2) {
        if (moved <= slop(e)) this.cancel();
      } else if (e.button === 0 && moved <= slop(e)) {
        at = [e.clientX, e.clientY];
      } else if (e.button === 0 && this.tool === "road" && !this.drawsByDrag() && moved <= 4 * slop(e)) {
        // Straight streets are drawn click to click: a click that wobbled
        // a little still places its point where the button went down.
        at = d;
      }
      if (!at) return;
      if (e.pointerType !== "touch") {
        this.click(at[0], at[1]);
        return;
      }
      // A finger tap: not if a two-finger gesture just ended (its last
      // finger lifting), and only once no second finger lands right after.
      if (this.downTime - this.multiEnded < TAP_QUIET_MS) return;
      const [x, y] = at;
      this.tapTimer = window.setTimeout(() => {
        this.tapTimer = 0;
        this.click(x, y);
      }, TAP_WAIT_MS);
    });
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("pointermove", (e) => {
      const down = this.downAt && this.pointers.size === 1 && !this.multiTouch;
      // Touch has no hover: the preview follows a finger only while it is down.
      if (e.pointerType === "touch" && !down) return;
      this.moveCursor(e.clientX, e.clientY);
      // A finger waits a moment before drawing, so a second finger has
      // time to land and make it a two-finger gesture.
      const settled = e.pointerType !== "touch" || e.timeStamp - this.downTime > TAP_WAIT_MS;
      if (down && settled && this.downGround && !this.dragging && this.drawsByDrag() && Math.hypot(e.clientX - this.downAt![0], e.clientY - this.downAt![1]) > slop(e)) {
        this.startDrag();
      }
      if (this.dragging && this.paint && this.cursor && dist(this.paint.last, this.cursor) >= PARK_PAINT_STEP_M) {
        // The stroke is drawn here as it goes and laid out in one go when
        // the button comes up: one rebuild per stroke, not per step.
        this.paint.last = this.cursor;
        this.paint.points.push(this.cursor);
        this.showPreview();
      }
      if (this.dragging && this.tool === "road" && this.editable && this.shape === "freeform" && this.pts.length && this.cursor) {
        const last = this.pts[this.pts.length - 1];
        if (!last || dist(last, this.cursor) >= PAINT_STEP_M) this.pts.push(this.cursor);
      }
      this.showPreview();
    });
    window.addEventListener("keydown", (e) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement || e.target instanceof HTMLTextAreaElement) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        this.undo();
      } else if (e.key === "Escape") {
        if (this.pts.length || this.stops.length) this.cancel();
        else this.choose(document.querySelector<HTMLButtonElement>('#tools button[data-tool="look"]')!);
      } else if (e.key === "Backspace" && (this.pts.length || this.stops.length)) {
        e.preventDefault();
        this.undo();
      } else if (e.key === "Enter" && this.tool === "line") {
        this.finishLine();
      } else if (e.key === "Enter" && this.tool === "road") {
        this.finishFreeform();
      } else if (this.tool === "road" && this.editable && !e.ctrlKey && !e.metaKey && !e.altKey) {
        // 1-4 pick the road shape, as on the shape buttons.
        const i = ["1", "2", "3", "4"].indexOf(e.key);
        if (i >= 0) this.chooseShape(SHAPES[i]);
      }
    });
  }

  /** The chosen tool, for a bug report (see report.ts). */
  toolState() {
    return {
      tool: this.tool,
      kind: this.tool === "road" ? this.kind : undefined,
      shape: this.tool === "road" ? this.shape : undefined,
      vehicle: this.tool === "line" ? this.vehicle : undefined,
      placed: this.tool === "line" ? this.stops.length : this.pts.length,
    };
  }

  /** A new city: back to looking around. */
  reset() {
    this.pending = [];
    this.cancel();
    this.choose(document.querySelector<HTMLButtonElement>('#tools button[data-tool="look"]')!);
  }

  /**
   * The network after a new city (`edit` false) or after an edit. `ok` is
   * false when the edit changed nothing. `signals` lists the signalised
   * approaches, [node, from, phase] each.
   */
  setNetwork(
    positions: Float32Array,
    streets: Uint32Array,
    drawn: DrawnLine[],
    canUndo: boolean,
    editable: boolean,
    edit = true,
    ok = true,
    signals: Uint32Array = new Uint32Array(),
    stations: Station[] = [],
  ) {
    this.stations = stations;
    this.positions = positions;
    this.netVersion++;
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
    if (!edit) this.pending = [];
    else {
      const done = this.pending.shift();
      if (!ok) this.flash(done?.fail ?? "Nothing changed.", true);
    }
    this.editable = editable;
    $("shape-box").hidden = !(this.tool === "road" && editable);
    this.canUndo = canUndo;
    for (const b of document.querySelectorAll<HTMLButtonElement>('#tools button[data-tool="road"], #tools button[data-tool="line"]')) {
      b.disabled = !editable && !(b.dataset.tool === "road");
    }
    this.showLines(drawn);
    this.hint();
    this.showPreview();
  }

  /**
   * Sends an edit; `road` is what it builds, kept as a ghost until the
   * simulation answers, and `fail` what to say if it changes nothing.
   */
  private edit(m: ToWorker, road: Point[] = [], fail = "Nothing changed.") {
    this.pending.push({ road, fail });
    this.send(m);
  }

  /** Undo: the last placed point of the road being drawn, else the last edit. */
  private undo() {
    if (this.tool === "road" && this.pts.length) {
      this.pts.pop();
      if (!this.pts.length) this.tangent = undefined;
    } else if (this.tool === "line" && this.stops.length) {
      this.stops.pop();
    } else {
      this.edit({ type: "undo" }, [], "Nothing to undo.");
      this.flash("Undone.", false);
    }
    this.hint();
    this.showPreview();
  }

  private choose(b: HTMLButtonElement) {
    this.cancel();
    this.tool = b.dataset.tool as Tool;
    this.armed = "";
    if (b.dataset.public) this.publicKind = Number(b.dataset.public);
    if (this.tool !== "inspect") this.lot = [];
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
    this.showPreview();
  }

  /** Shows `text` in place of the hint for a few seconds. */
  private flash(text: string, bad: boolean) {
    this.note = { text, bad };
    clearTimeout(this.noteTimer);
    this.noteTimer = window.setTimeout(() => {
      this.note = undefined;
      this.hint();
    }, bad ? 4000 : 1500);
    this.hint();
  }

  private hint() {
    const h = $("hint");
    const touch = matchMedia("(pointer: coarse)").matches;
    const editableHint = "Drawing new streets needs a blank map: press New blank map.";
    h.classList.toggle("bad", !!this.note?.bad);
    h.classList.toggle("good", !!this.note && !this.note.bad);
    if (this.note) {
      h.textContent = this.note.text;
    } else {
      switch (this.tool) {
        case "look":
          h.textContent = touch
            ? "Drag to move, pinch to zoom, drag with two fingers to turn."
            : "Drag or WASD to move, Q/E or middle-drag to turn, scroll or R/F to zoom.";
          break;
        case "road":
          h.textContent = !this.editable ? "Click a street to rebuild it as this kind. " + editableHint : this.roadHint(touch);
          break;
        case "inspect":
          h.textContent = `${touch ? "Tap" : "Click"} a lot to see a developer's sums for it: its rents, what would pay to build there, and why it is empty or not.`;
          break;
        case "bulldoze":
          h.textContent = "Click a street to remove it.";
          break;
        case "public": {
          const name = PUBLIC_NAMES[this.publicKind];
          const what =
            this.publicKind === 2
              ? "Children of 6 to 13 who live nearest it go there, and families pay more to live within a walk."
              : this.publicKind === 5
                ? "Teenagers of 14 to 17 who live nearest it go there, and families pay more to live within a walk."
                : this.publicKind === 6
                  ? "Students of 18 to 21 come to it from across town."
                  : this.publicKind === 3
                ? "People go there in their free time and on errands, and homes within a walk are worth more."
                : "People go there on errands, and homes within a walk are worth more.";
          h.textContent = `${touch ? "Tap" : "Click"} an empty lot to build a ${name}. ${what} It employs staff and the city pays to run it. Where something already stands, ${touch ? "tap" : "click"} twice to replace it. ${touch ? "Tap" : "Click"} a ${name} again to take it down.`;
          break;
        }
        case "park":
          h.textContent = `${touch ? "Tap" : "Click"} an empty lot to make it a park, or drag to paint park over empty lots and open ground (a block's empty middle, or beside a park). Painting never knocks anything down: to replace a building, ${touch ? "tap" : "click"} its lot twice. Homes a short walk away are worth more and people come to spend their free time, but nobody can build there and the city pays the upkeep. To remove a park, use Clear park.`;
          break;
        case "unpark":
          h.textContent = `${touch ? "Tap" : "Click"} a park, or drag across parks, to give the land back to developers.`;
          break;
        case "signal":
          h.textContent = `${touch ? "Tap" : "Click"} a junction to switch its traffic lights on or off. ${this.lit.size} junctions have lights; by default every junction on an avenue does.`;
          break;
        case "line": {
          const name = STATION_NAMES[this.vehicle];
          const have = this.stations.some((st) => st.vehicle === VEHICLE_NAMES[this.vehicle]);
          h.textContent = this.stops.length
            ? `${this.stops.length} stop${this.stops.length > 1 ? "s" : ""}. Click more stops, then Finish line (Enter).` +
              (this.vehicle === 2 ? " Each metro stop gets a subway station; trains run straight underground." : " Vehicles follow the streets between stops.")
            : have
              ? `Click a ${name} to start a line from it, or a street corner to build another ${name}.`
              : `Click a street corner to build a ${name}. Lines start from stations.`;
          break;
        }
      }
    }
    ($("undo") as HTMLButtonElement).disabled = !this.canUndo && !this.pts.length && !this.stops.length;
    const buildFree = this.tool === "road" && this.shape === "freeform" && this.pts.length >= 2;
    $("finish").hidden = !((this.tool === "line" && this.stops.length >= 2) || buildFree);
    $("finish").textContent = this.tool === "line" ? "Finish line" : "Build road";
    $("stop-road").hidden = !(this.tool === "road" && this.pts.length);
    this.showMeasure();
  }

  /** What to do next with the road tool, for the shape and stage. */
  private roadHint(touch: boolean): string {
    const click = touch ? "Tap" : "Click";
    const stop = touch ? "Stop cancels." : "Esc cancels, Backspace takes back a point.";
    const n = this.pts.length;
    if (this.dragging && this.dragStarted) {
      return this.shape === "curve" ? "Let go at the bend point, then click where the curve ends." : "Let go where the road ends.";
    }
    switch (this.shape) {
      case "straight":
        return n ? `${click} where the street ends. ${stop}` : `${click} where the street starts, then where it ends.`;
      case "curve":
        if (n === 0) return `${click} where the curve starts, or drag from the start to the bend point.`;
        if (n === 1)
          return this.tangent
            ? `${click} how far the road runs on before it bends; it carries on smoothly from the last curve. ${stop}`
            : `${click} the bend point: the curve heads for it. ${stop}`;
        return `${click} where the curve ends. ${stop}`;
      case "freeform":
        return n === 0
          ? `Drag to paint a road, or ${click.toLowerCase()} points it bends smoothly through.`
          : `${click} more points, then ${touch ? "Build road" : "Enter, or click the last point again"}. ${stop}`;
      case "circle":
        return n ? `${click} to set the radius. ${stop}` : `${click} the centre of a ring road, or drag out from the centre.`;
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
    this.hint();
    this.showPreview();
  }

  private moveCursor(x: number, y: number) {
    this.screen = [x, y];
    this.cursor = this.view.groundPoint(x, y);
  }

  private grid(): number {
    return Number(($("snap") as HTMLSelectElement).value);
  }

  /**
   * The point a click means, in order: a nearby junction or street end;
   * else the nearest point on a nearby street (a T-junction); else, going
   * on from `from` with angle guides on, a direction within a few degrees
   * of a multiple of 15 (measured from the street at `from`, if any)
   * snaps onto it; else the snapped grid point, or the point itself.
   */
  private snapPoint(p: Point, from?: Point): Snap {
    const n = this.nearestNode(p, SNAP_M);
    if (n >= 0) return { p: this.node(n), how: "node" };
    const onStreet = this.nearestOnStreet(p, SNAP_M);
    if (onStreet) return { p: onStreet[0], how: "street", street: onStreet[1] };
    const grid = this.grid();
    if (from && ($("angles") as HTMLInputElement).checked && dist(p, from) > 1) {
      const base = this.baseAngle(from);
      const step = (ANGLE_STEP * Math.PI) / 180;
      const raw = Math.atan2(p[1] - from[1], p[0] - from[0]);
      const a = base + Math.round((raw - base) / step) * step;
      let off = Math.abs(raw - a) % (2 * Math.PI);
      off = Math.min(off, 2 * Math.PI - off);
      if (off <= (ANGLE_PULL * Math.PI) / 180) {
        const unit = grid || 1;
        const len = Math.max(unit, Math.round(dist(p, from) / unit) * unit);
        const dir: Point = [Math.cos(a), Math.sin(a)];
        return { p: [from[0] + len * dir[0], from[1] + len * dir[1]], how: "guide", guide: [from, dir] };
      }
    }
    if (!grid) return { p, how: "free" };
    return { p: [Math.round(p[0] / grid) * grid, Math.round(p[1] / grid) * grid], how: "grid" };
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

  /** The streets (end nodes and kind) that meet at node `n`. */
  private streetsAt(n: number): [number, number, number][] {
    const out: [number, number, number][] = [];
    if (n < 0) return out;
    for (let i = 0; i < this.streets.length; i += 4) {
      const [a, b, kind] = [this.streets[i], this.streets[i + 1], this.streets[i + 2]];
      if (kind !== 4 && (a === n || b === n)) out.push([a, b, kind]);
    }
    return out;
  }

  /** The nearest point on a street within `radius`, and that street's end nodes and kind. */
  private nearestOnStreet(p: Point, radius: number): [Point, [number, number, number]] | undefined {
    let best: [Point, [number, number, number]] | undefined;
    let bestD = radius;
    for (let i = 0; i < this.streets.length; i += 4) {
      const [a, b, kind] = [this.streets[i], this.streets[i + 1], this.streets[i + 2]];
      if (kind === 4) continue;
      const [q, d] = project(p, this.node(a), this.node(b));
      if (d <= bestD) {
        bestD = d;
        best = [q, [a, b, kind]];
      }
    }
    return best;
  }

  /** The bend point of a curve continuing smoothly: on the ray along the last curve's end. */
  private onTangent(from: Point, p: Point): Point {
    const t = this.tangent!;
    const along = Math.max(5, (p[0] - from[0]) * t[0] + (p[1] - from[1]) * t[1]);
    return [from[0] + t[0] * along, from[1] + t[1] * along];
  }

  /** Where the next click would go, for the current shape and stage. */
  private target(p: Point): Snap {
    const n = this.pts.length;
    if (this.shape === "curve" && n === 1 && this.tangent) {
      const from = this.pts[0];
      return { p: this.onTangent(from, p), how: "guide", guide: [from, this.tangent] };
    }
    if (this.shape === "circle" && n === 1) {
      // The rim passes through a nearby node, else the radius is whole
      // grid steps of up to 5 m.
      const c = this.pts[0];
      const node = this.nearestNode(p, SNAP_M);
      const unit = Math.min(5, this.grid() || 1);
      const r = node >= 0 ? dist(c, this.node(node)) : Math.round(dist(c, p) / unit) * unit;
      const d = Math.max(dist(c, p), 1e-6);
      return { p: [c[0] + ((p[0] - c[0]) * r) / d, c[1] + ((p[1] - c[1]) * r) / d], how: node >= 0 ? "node" : "free" };
    }
    return this.snapPoint(p, n ? this.pts[n - 1] : undefined);
  }

  /** Why a click at `q` cannot be built now, if it cannot. */
  private problem(q: Point): string | undefined {
    const n = this.pts.length;
    if (!n) return undefined;
    const last = this.pts[n - 1];
    switch (this.shape) {
      case "straight":
        return dist(q, last) < MIN_ROAD ? "Too short: move the end away from the start." : undefined;
      case "curve":
        if (n === 1) return dist(q, last) < MIN_ROAD ? "Put the bend point away from the start." : undefined;
        return dist(q, this.pts[0]) < MIN_ROAD ? "The curve has to end away from where it starts." : undefined;
      case "freeform":
        return undefined;
      case "circle": {
        const r = dist(this.pts[0], q);
        if (r < MIN_RADIUS) return `Too small: a ring needs a radius of at least ${MIN_RADIUS} m.`;
        if (r > MAX_RADIUS) return `Too big: a ring can be at most ${MAX_RADIUS / 1000} km across the radius.`;
        return undefined;
      }
    }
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

  /** Sends a road to the simulation. */
  private build(shape: RoadShape, points: number[], road: Point[]) {
    this.edit({ type: "drawShape", shape: SHAPES.indexOf(shape), points, kind: this.kind }, road, "Nothing was built there: both ends snapped to the same point.");
  }

  private finishFreeform() {
    if (this.shape !== "freeform" || this.pts.length < 2) return;
    this.build("freeform", this.pts.flat(), freeform(this.pts));
    this.pts = [];
    this.hint();
    this.showPreview();
  }

  /** Whether a drag draws with the current tool: every road shape but straight, which is click to click, and parks. */
  private drawsByDrag(): boolean {
    return (this.tool === "road" && this.editable && this.shape !== "straight") || this.tool === "park" || this.tool === "unpark";
  }

  /** The city's parks changed: `PARK_STRIDE` floats per piece, as in `Sim.parks`. */
  setParks(parks: Float32Array<ArrayBufferLike>, ok = true) {
    this.parks = parks;
    if (!ok && this.parkClick) {
      this.flash(
        this.tool === "unpark"
          ? "No park there to clear."
          : this.tool === "park"
          ? "No room there: parks go on empty lots or open ground, not on streets or water."
          : "No lot there: public buildings go on the lots along streets.",
        true,
      );
    }
    this.parkClick = false;
  }

  /**
   * Where the simulation would put a station pointed at `p`, as
   * `Sim.station_site` answers (empty: no street near); undefined until it
   * has answered. Asks again when the pointer moves a metre or the
   * network changes; meanwhile the last answer stands.
   */
  private siteFor(p: Point): number[] | undefined {
    const key = `${this.vehicle}:${Math.round(p[0])},${Math.round(p[1])}:${this.netVersion}`;
    if (this.site.key === key) return this.site.data;
    if (this.siteAsked !== key) {
      this.siteAsked = key;
      this.ask({ type: "stationSite", vehicle: this.vehicle, x: p[0], y: p[1], key });
    }
    return this.site.vehicle === this.vehicle && this.site.net === this.netVersion ? this.site.data : undefined;
  }

  /** The simulation's answer to a `stationSite` question. */
  siteAnswer(key: string, site: number[]) {
    const [vehicle, , net] = key.split(":");
    this.site = { key, data: site, vehicle: Number(vehicle), net: Number(net) };
    this.showPreview();
  }

  /** The city's lots (see `Sim.lots`) and, with a new network, how it builds on them (`Sim.public_forms`). */
  setLots(lots: Float32Array<ArrayBufferLike>, forms?: number[]) {
    this.lots = lots;
    if (forms) this.forms = forms;
    this.showPreview();
  }

  /** Whether `p` lies in one of the city's parks. */
  private inPark([x, y]: Point): boolean {
    const r = this.parks;
    for (let i = 0; i + PARK_STRIDE <= r.length; i += PARK_STRIDE) {
      let inside = true;
      let sign = 0;
      for (let k = 0; k < 4 && inside; k++) {
        const [ax, ay, bx, by] = [r[i + 2 * k], r[i + 2 * k + 1], r[i + ((2 * k + 2) % 8)], r[i + ((2 * k + 3) % 8)]];
        const c = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
        if (c !== 0) {
          if (sign && Math.sign(c) !== sign) inside = false;
          sign = Math.sign(c);
        }
      }
      if (inside) return true;
    }
    return false;
  }

  /** Sends a park edit for the lot at `p`. */
  private parkAt(p: Point, on: boolean) {
    this.send({ type: "park", x: p[0], y: p[1], on });
  }

  private startDrag() {
    this.dragging = true;
    if ((this.tool === "park" || this.tool === "unpark") && this.downGround) {
      // The park tool's drag only adds park (on empty lots and open
      // ground); clearing is the Clear park tool's.
      const on = this.tool === "park";
      this.paint = { on, last: this.downGround, points: [this.downGround] };
      this.flash(on ? "Painting park over empty lots and open ground…" : "Clearing parks…", false);
      return;
    }
    this.dragBase = this.pts.length;
    if (this.tool !== "road" || !this.editable || this.pts.length) return;
    // A drag on empty ground starts a road at the press point.
    const start = this.target(this.downGround!).p;
    this.clickRoad(start);
    this.dragStarted = true;
    this.hint();
  }

  /** The end of a drag: `commit` places the point under the finger. */
  private endDrag(commit: boolean) {
    const was = this.dragging;
    this.dragging = false;
    if (this.paint) {
      const { on, points } = this.paint;
      if (commit && this.cursor) points.push(this.cursor);
      this.paint = undefined;
      if (commit) {
        this.send({ type: "parkStroke", points: points.flat(), on });
        this.flash(on ? "Laying out the park…" : "Clearing parks…", false);
      }
      this.showPreview();
      return;
    }
    if (!was || this.tool !== "road" || !this.editable) return;
    if (!commit) {
      // Dropped (a second finger landed): take back what the drag placed.
      this.pts.length = Math.min(this.pts.length, this.dragBase);
      if (!this.pts.length) this.tangent = undefined;
      this.dragStarted = false;
      this.hint();
      this.showPreview();
      return;
    }
    if (this.shape === "freeform") {
      if (this.cursor && dist(this.cursor, this.pts[this.pts.length - 1]) > 1) {
        this.pts.push(this.snapPoint(this.cursor).p);
      }
      if (this.dragStarted) this.finishFreeform();
    } else if (this.cursor) {
      this.clickRoad(this.target(this.cursor).p);
    }
    this.dragStarted = false;
    this.hint();
    this.showPreview();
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

  /** The station whose ground holds `p`, else the nearest within `radius` m of its stop (of kind `vehicle` if given), or -1. */
  private stationNear(p: Point, vehicle?: string, radius = STATION_PICK_M): number {
    let best = -1;
    let bestD = radius;
    const on = this.stations.findIndex((st) => (!vehicle || st.vehicle === vehicle) && inQuad(st.outline ?? [], p));
    if (on >= 0) return on;
    this.stations.forEach((st, i) => {
      if (vehicle && st.vehicle !== vehicle) return;
      const d = dist(this.node(st.node), p);
      if (d <= bestD) {
        bestD = d;
        best = i;
      }
    });
    return best;
  }

  private node(n: number): Point {
    return [this.positions[2 * n], this.positions[2 * n + 1]];
  }

  /**
   * Whether a click putting the city's `kind` at `p` must wait for a
   * second one: the lot there has something else standing on it. The
   * first click arms that lot (its preview turns red and says what goes);
   * a second click on the same lot replaces it.
   */
  private needsSecondClick(p: Point, kind: number, name: string): boolean {
    const lot = lotAt(this.lots, p);
    if (!lot || !lot.built || lot.public === kind) {
      this.armed = "";
      return false;
    }
    const key = lot.corners.flat().join(",");
    if (this.armed === key) {
      this.armed = "";
      return false;
    }
    this.armed = key;
    const what = lot.public ? `the ${PUBLIC_NAMES[lot.public]}` : "the building";
    const touch = matchMedia("(pointer: coarse)").matches;
    this.flash(`${touch ? "Tap" : "Click"} again to knock down ${what} here and put a ${name} in its place.`, true);
    this.showPreview();
    return true;
  }

  private click(x: number, y: number) {
    this.moveCursor(x, y);
    const p = this.cursor;
    if (!p) return;
    switch (this.tool) {
      case "inspect":
        this.ask({ type: "inspectLot", x: p[0], y: p[1] });
        break;
      case "public": {
        const name = PUBLIC_NAMES[this.publicKind];
        if (this.needsSecondClick(p, this.publicKind, name)) break;
        this.send({ type: "public", x: p[0], y: p[1], kind: this.publicKind });
        this.parkClick = true;
        this.flash(`Building a ${name}… (click it again to take it down)`, false);
        break;
      }
      case "park": {
        const lot = lotAt(this.lots, p);
        if (lot?.public === 1 || (!lot && this.inPark(p))) {
          this.flash("That is a park already. To remove it, use Clear park.", false);
          break;
        }
        if (this.needsSecondClick(p, 1, "park")) break;
        this.parkAt(p, true);
        this.parkClick = true;
        this.flash("Laying out a park…", false);
        break;
      }
      case "unpark": {
        this.parkAt(p, false);
        this.parkClick = true;
        this.flash("Giving the park back to developers…", false);
        break;
      }
      case "road": {
        if (!this.editable) {
          const street = this.view.pickStreet(x, y);
          if (street) {
            this.edit({ type: "street", a: street[0], b: street[1], kind: this.kind });
            this.flash("Rebuilding that street…", false);
          }
          return;
        }
        this.clickRoad(this.target(p).p);
        break;
      }
      case "bulldoze": {
        const st = this.stationNear(p, undefined, STATION_PICK_M / 2);
        if (st >= 0) {
          this.edit({ type: "removeStation", index: st }, [], "Nothing changed.");
          this.flash(`Removing that ${STATION_NAMES[VEHICLE_NAMES.indexOf(this.stations[st].vehicle)]} and its lines…`, false);
          break;
        }
        const street = this.view.pickStreet(x, y);
        if (street) {
          this.edit({ type: "street", a: street[0], b: street[1], kind: 4 });
          this.flash("Removing that street…", false);
        } else this.flash("No street there to remove.", true);
        break;
      }
      case "signal": {
        const n = this.nearestJunction(p);
        if (n >= 0) {
          this.edit({ type: "signal", node: n }, [], "Traffic lights need a junction where three or more streets meet.");
          this.flash(this.lit.has(n) ? "Switching those lights off…" : "Switching those lights on…", false);
        } else this.flash("No junction there: click nearer to where streets meet.", true);
        break;
      }
      case "line": {
        const name = VEHICLE_NAMES[this.vehicle];
        if (!this.stops.length) {
          // Not building yet: click a station to start a line from it,
          // anywhere else to place one.
          const st = this.stationNear(p, name);
          if (st >= 0) {
            this.stops = [this.stations[st].node];
            this.flash(`Line from this ${STATION_NAMES[this.vehicle]}: click its stops in order, then Finish line (Enter).`, false);
            break;
          }
          const site = this.siteFor(p);
          if (site && !site.length) {
            this.flash(`A ${STATION_NAMES[this.vehicle]} goes beside a street: click nearer to one.`, true);
            return;
          }
          if (site && !site[4]) {
            this.flash(STATION_FAIL[this.vehicle], true);
            return;
          }
          // The simulation fits it beside the street where it has room.
          this.edit({ type: "placeStationAt", vehicle: this.vehicle, x: p[0], y: p[1] }, [], STATION_FAIL[this.vehicle]);
          this.flash(`Building a ${STATION_NAMES[this.vehicle]}… then click it to start a line.`, false);
          break;
        }
        const n = this.nearestNode(p, STOP_PICK_M);
        if (n < 0) {
          this.flash("Stops go on street corners: click nearer to one.", true);
          return;
        }
        if (this.stops[this.stops.length - 1] === n) return;
        this.stops.push(n);
        break;
      }
      case "look": {
        // Clicking a station starts a line from it.
        const st = this.stationNear(p);
        if (st < 0 || !this.editable) return;
        const kind = VEHICLE_NAMES.indexOf(this.stations[st].vehicle);
        const b = document.querySelector<HTMLButtonElement>(`#tools button[data-tool="line"][data-vehicle="${kind}"]`);
        if (!b) return;
        this.choose(b);
        this.stops = [this.stations[st].node];
        this.flash(`Line from this ${STATION_NAMES[kind]}: click its stops in order, then Finish line (Enter).`, false);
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
    const why = this.problem(q);
    if (why) {
      this.flash(why, true);
      return;
    }
    const last = this.pts[n - 1];
    switch (this.shape) {
      case "straight":
        // One street per two clicks: the next click starts a new one
        // (snapping to this one's end if it is near).
        this.build("straight", [...last, ...q], [last, q]);
        this.pts = [];
        break;
      case "curve":
        if (n === 1) {
          this.pts.push(q);
        } else {
          const [a, c] = this.pts;
          this.build("curve", [...a, ...c, ...q], bend(a, c, q));
          // The next curve leaves the way this one arrives.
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
        const r = dist(c, q);
        this.build("circle", [c[0], c[1], r], circle(c, r));
        this.pts = [];
        break;
      }
    }
  }

  /** Length (and radius or angle) of the road being drawn, beside the hint. */
  private showMeasure() {
    const m = $("measure");
    const waiting = this.pending.length ? `building ${this.pending.length}…` : "";
    m.textContent = waiting;
    if (this.tool !== "road" || !this.editable || !this.pts.length || !this.cursor) return;
    const q = this.target(this.cursor).p;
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
    if (waiting) parts.push(waiting);
    m.textContent = parts.join(" · ");
  }

  private finishLine() {
    if (this.stops.length < 2) return;
    const headway = Number(($("headway") as HTMLSelectElement).value);
    this.edit({ type: "addLine", vehicle: this.vehicle, stops: this.stops, headway }, [], "No line added: it needs two different stops its vehicles can reach along the streets.");
    this.stops = [];
    this.flash("Adding the line…", false);
    this.showPreview();
  }

  private showPreview() {
    const px = this.view.metresPerPixel();
    const layers: PreviewLayer[] = [];
    this.showGhost(layers, px);
    if (this.paint) {
      // The park stroke so far, about as wide as the brush paints.
      const line = this.paint.points.length > 1 ? this.paint.points : [this.paint.points[0], this.paint.points[0]];
      layers.push({ line, width: PARK_STROKE_M, color: this.paint.on ? 0x4f8f3a : 0xb83a2e, opacity: 0.55 });
    }
    // Roads on their way to the simulation.
    for (const { road } of this.pending) {
      if (road.length >= 2) layers.push({ line: road, width: ROAD_WIDTH[this.kind] ?? 8, color: PENDING_COLOR, opacity: 0.55 });
    }
    if (this.tool === "road" && this.editable) {
      const snap = this.cursor ? this.target(this.cursor) : undefined;
      const why = snap ? this.problem(snap.p) : undefined;
      const color = why ? BAD_COLOR : ROAD_COLOR[this.kind];
      if (snap?.guide) {
        // The angle guide the cursor is on, drawn well past the cursor.
        const [o, d] = snap.guide;
        const far = Math.max(400, 3 * dist(o, snap.p));
        layers.push({ line: [o, [o[0] + d[0] * far, o[1] + d[1] * far]], width: Math.max(1, 2 * px), color: GUIDE_COLOR, opacity: 0.5 });
      }
      if (this.pts.length) {
        if (this.shape === "curve" && (this.pts.length === 2 || snap)) {
          // The curve's frame: start, bend point, end.
          const frame = snap ? [...this.pts, snap.p] : this.pts;
          layers.push({ line: frame, width: Math.max(1, 1.5 * px), color: 0xffffff, opacity: 0.45 });
        }
        if (this.shape === "circle") layers.push({ line: snap ? [this.pts[0], snap.p] : [], width: Math.max(1, 1.5 * px), color: 0xffffff, opacity: 0.45 });
        layers.push({ line: this.trace(snap?.p), width: ROAD_WIDTH[this.kind], color, opacity: 0.7 });
        layers.push({ dots: this.pts, dot: 6 * px, color: 0xffffff, opacity: 0.95 });
      }
      if (snap) {
        const joins = snap.how === "node" || snap.how === "street";
        const ring = why ? BAD_COLOR : joins ? JOIN_COLOR : snap.how === "guide" ? GUIDE_COLOR : FREE_COLOR;
        // Joining: light up the streets it joins, so it is plain which.
        if (joins && !why) {
          const streets = snap.street ? [snap.street] : this.streetsAt(this.nearestNode(snap.p, 0.5));
          const width = Math.max(...streets.map(([, , kind]) => ROAD_WIDTH[kind] || 4)) + 2;
          layers.push({ paths: streets.map(([a, b]) => [this.node(a), this.node(b)]), width, color: JOIN_COLOR, opacity: 0.45 });
        }
        // A ring round the spot and a dot on it: where the road will start or end.
        layers.push({ rings: [snap.p], ring: (joins ? 14 : 11) * px, color: ring, opacity: 0.95 });
        layers.push({ dots: [snap.p], dot: 3 * px, color: joins && !why ? 0xffffff : ring, opacity: 0.95 });
      }
    } else if ((this.tool === "road" || this.tool === "bulldoze") && this.screen) {
      // Rebuild or remove: light up the street under the cursor.
      const street = this.view.pickStreet(this.screen[0], this.screen[1]);
      if (street) {
        const color = this.tool === "bulldoze" ? BAD_COLOR : ROAD_COLOR[this.kind];
        layers.push({ line: [this.node(street[0]), this.node(street[1])], width: 16, color, opacity: 0.8 });
      }
    } else if (this.tool === "line") {
      const color = lineColor(`x ${10 + this.vehicle}`, VEHICLE_NAMES[this.vehicle]);
      const pts = this.stops.map((n) => this.node(n));
      const hover = this.cursor ? this.nearestNode(this.cursor, STOP_PICK_M) : -1;
      const way = hover >= 0 && hover !== this.stops[this.stops.length - 1] ? [...this.stops, hover] : this.stops;
      if (!this.stops.length) {
        // Stations of this kind are where lines start: ring them all.
        const name = VEHICLE_NAMES[this.vehicle];
        const mine = this.stations.filter((st) => st.vehicle === name).map((st) => this.node(st.node));
        if (mine.length) layers.push({ rings: mine, ring: 16 * px, color, opacity: 0.9 });
        const st = this.cursor ? this.stationNear(this.cursor, name) : -1;
        if (st >= 0) layers.push({ rings: [this.node(this.stations[st].node)], ring: 20 * px, color: JOIN_COLOR, opacity: 0.95 });
      } else {
        layers.push({ line: this.wayOf(way), width: 5, dots: pts, dot: 7 * px, color });
      }
    }
    if (this.lot.length) layers.push({ line: [...this.lot, this.lot[0]], width: Math.max(1.5, 3 * px), color: LOT_COLOR, opacity: 0.95 });
    this.view.setPreviewLayers(layers);
    this.showMeasure();
  }

  /**
   * The see-through model of what a click would put up under the cursor,
   * where it would stand (see `CityScene.setGhost`), with flat marks for
   * its spot added to `layers`; red where the click would not build it
   * or would take it down.
   */
  private showGhost(layers: PreviewLayer[], px: number) {
    const p = this.cursor;
    if (!p || this.dragging || !["park", "unpark", "public", "line", "signal"].includes(this.tool)) {
      this.view.setGhost("");
      return;
    }
    if (this.tool === "unpark") {
      // What a click would clear: a park lot, or open ground's park.
      this.view.setGhost("");
      const lot = lotAt(this.lots, p);
      if (lot?.public === 1) layers.push({ line: [...lot.corners, lot.corners[0]], width: Math.max(1.5, 3 * px), color: BAD_COLOR, opacity: 0.95 });
      else if (!lot && this.inPark(p)) layers.push({ rings: [p], ring: 11 * px, color: BAD_COLOR, opacity: 0.9 });
      return;
    }
    if (this.tool === "park" || this.tool === "public") {
      const lot = lotAt(this.lots, p);
      if (!lot) {
        // Off the lots a park can go on any open ground;
        // nothing else can go there, and a red mark says so.
        this.view.setGhost("");
        if (this.tool === "public") layers.push({ rings: [p], ring: 11 * px, color: BAD_COLOR, opacity: 0.9 });
        return;
      }
      const kind = this.tool === "park" ? 1 : this.publicKind;
      if (kind === 1 && lot.public === 1) {
        // A park already: the park tool leaves it be (Clear park removes it).
        this.view.setGhost("");
        layers.push({ line: [...lot.corners, lot.corners[0]], width: Math.max(1.5, 2 * px), color: FREE_COLOR, opacity: 0.6 });
        return;
      }
      const key = lot.corners.flat().join(",");
      // Moving off an armed lot disarms it.
      if (this.armed && this.armed !== key) this.armed = "";
      // Red where the click would take something down: what is already
      // there (a public building clicked again), or, once armed, what the
      // second click replaces. A building in the way shows its lot amber
      // until then.
      const replaces = lot.built && lot.public !== kind;
      const ok = lot.public !== kind && (!replaces || this.armed !== key);
      const floors = this.forms[kind] ?? (kind === 1 ? 0 : 2);
      const footprint = lot.area * (this.forms[0] ?? 0.6);
      this.view.setGhost(`lot:${lot.index}:${kind}:${lot.corners.flat().join(",")}`, ok, () => this.view.lotModel(lot.corners, footprint, floors, lot.lane, kind));
      const edge = !ok ? BAD_COLOR : replaces ? REPLACE_COLOR : JOIN_COLOR;
      layers.push({ line: [...lot.corners, lot.corners[0]], width: Math.max(1.5, (replaces ? 4 : 3) * px), color: edge, opacity: 0.95 });
      return;
    }
    if (this.tool === "signal") {
      // The junction a click would switch: lights going up, or (red) coming down.
      const n = this.nearestJunction(p);
      if (n < 0) {
        this.view.setGhost("");
        return;
      }
      const on = !this.lit.has(n);
      this.view.setGhost(`signal:${n}`, on, () => this.view.signalsModel(n));
      layers.push({ rings: [this.node(n)], ring: 11 * px, color: on ? LIGHTS_ON_COLOR : BAD_COLOR, opacity: 0.95 });
      return;
    }
    // Lines: a station where a line would start, then a stop at each corner clicked.
    const kind = VEHICLE_NAMES[this.vehicle] as TransitKind;
    const hover = this.nearestNode(p, STOP_PICK_M);
    if (!this.stops.length) {
      const site = this.stationNear(p, kind) >= 0 ? undefined : this.siteFor(p);
      if (!site?.length) {
        // A click starts a line from the station there; or there is no street near.
        this.view.setGhost("");
        if (site) layers.push({ rings: [p], ring: 11 * px, color: BAD_COLOR, opacity: 0.9 });
        return;
      }
      // Where the simulation fits it: beside the street, facing along it.
      const [x, y, dx, dy, fits] = site;
      const outline = site.slice(5);
      const corners: Point[] = [0, 2, 4, 6].map((i) => [outline[i], outline[i + 1]]);
      this.view.setGhost(`station:${kind}:${site.join(",")}`, fits === 1, () => this.view.siteModel(kind, [x, y], [dx, dy], outline));
      layers.push({ line: [...corners, corners[0]], width: Math.max(1.5, 3 * px), color: fits ? JOIN_COLOR : BAD_COLOR, opacity: 0.95 });
      return;
    }
    const last = this.stops[this.stops.length - 1];
    if (hover < 0 || hover === last) {
      this.view.setGhost("");
      return;
    }
    // Facing the way the vehicle arrives: from the corner before it on its way there.
    const stops = [...this.stops, hover];
    const key = `${this.vehicle}:${stops.join(",")}`;
    const routed = this.routed.key === key;
    const path = routed ? this.routed.path : [];
    const from = path.length >= 2 ? path[path.length - 2] : last;
    // Reached along the streets, or not yet known.
    const ok = !routed || path.length >= 2;
    // Every metro stop is a subway station, lined up with a street there.
    const model = () => (kind === "metro" ? this.view.stationModel(kind, hover, false) : this.view.stationModel(kind, hover, true, from, true));
    this.view.setGhost(`stop:${kind}:${hover}:${from}`, ok, model);
    layers.push({ rings: [this.node(hover)], ring: 11 * px, color: ok ? JOIN_COLOR : BAD_COLOR, opacity: 0.95 });
  }

  /** Outlines the lot the inspector reports on (corners in metres, flat [x, y, ...]); empty clears it. */
  showLot(outline: number[]) {
    this.lot = [];
    for (let i = 0; i + 1 < outline.length; i += 2) this.lot.push([outline[i], outline[i + 1]]);
    this.showPreview();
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
      li.textContent = this.editable ? "No lines yet. Build a station from the Transit tools, then click it to start a line." : "The demo town's lines are fixed.";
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
      remove.onclick = () => this.edit({ type: "removeLine", index: i });
      li.append(swatch, label, remove);
      list.appendChild(li);
    });
  }
}

/** A finger tap is placed this long after it lifts, unless a second finger lands first, ms. */
const TAP_WAIT_MS = 150;
/** A tap starting this soon after a two-finger gesture ended belongs to that gesture, ms. */
const TAP_QUIET_MS = 300;

/** How far a pointer may move and still be a click, pixels. */
function slop(e: PointerEvent): number {
  return e.pointerType === "touch" ? 14 : 8;
}
