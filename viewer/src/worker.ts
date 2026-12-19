// Runs the simulation off the main thread so the view stays smooth.
import init, { Sim } from "../pkg/lc_wasm.js";
import type { FromWorker, ToWorker } from "./protocol";
import type { TerrainData } from "./terrain";
import type { SaveSummary } from "./saves";

/** Floats per building record in `Sim.buildings`. */
const BUILDING_STRIDE = 19;

let sim: Sim | undefined;
const ready = init();

function post(msg: FromWorker, transfer: Transferable[] = []) {
  (self as unknown as Worker).postMessage(msg, transfer);
}

/** The land to draw: the simulation's graded ground. */
function terrainData(sim: Sim): TerrainData | undefined {
  const g = sim.graded_ground();
  if (!g.length) return undefined;
  const n = g[3] * g[4];
  return { info: g.slice(0, 5), height: g.slice(5, 5 + n), depth: g.slice(5 + n) };
}

function sendNetwork(edit: boolean, ok = true) {
  if (!sim) return;
  const positions = sim.node_positions();
  const streets = sim.streets();
  const heights = sim.node_heights();
  const bridges = sim.street_bridges();
  const signals = sim.signals();
  const parks = sim.parks();
  const lots = sim.lots();
  const terrain = edit ? undefined : terrainData(sim);
  const graded = edit ? sim.graded_heights() : undefined;
  const ground = graded?.length ? graded : undefined;
  const transfer: Transferable[] = [positions.buffer, streets.buffer, heights.buffer, bridges.buffer, signals.buffer, parks.buffer, lots.buffer];
  if (terrain) transfer.push(terrain.height.buffer, terrain.depth.buffer);
  if (ground) transfer.push(ground.buffer);
  post(
    {
      type: "network",
      positions,
      streets,
      heights,
      bridges,
      signals,
      parks,
      terrain,
      ground,
      lines: JSON.parse(sim.lines_json()),
      drawn: JSON.parse(sim.drawn_lines_json()),
      stations: JSON.parse(sim.stations_json()),
      lots,
      publicForms: Array.from(sim.public_forms()),
      canUndo: sim.can_undo(),
      editable: sim.editable(),
      worldSize: sim.world_size(),
      edit,
      ok,
    },
    transfer,
  );
}

/** `run` drives a day of traffic and returns its summary as JSON, or "" for none. */
function sendState(start: number, run?: (sim: Sim) => string) {
  if (!sim) return;
  const json = run?.(sim);
  const traffic = json ? { stats: JSON.parse(json), volume: sim.link_volume() } : undefined;
  const buildings = sim.buildings();
  const parks = sim.parks();
  const msg: FromWorker = {
    type: "state",
    day: sim.day(),
    households: sim.households(),
    people: sim.people(),
    buildings,
    arrivals: Array.from(sim.arrivals_today()),
    parks,
    budget: JSON.parse(sim.budget_json()),
    limits: JSON.parse(sim.limits_json()),
    traffic,
    ms: performance.now() - start,
  };
  const transfer: Transferable[] = [buildings.buffer, parks.buffer];
  if (traffic) transfer.push(traffic.volume.buffer);
  post(msg, transfer);
}

const LANDFORMS = ["Flat", "Hills", "RiverValley", "Lakes", "Highlands", "Coast"];

/** What a layout file says about its town, as a save summary. */
function layoutSummary(json: string): SaveSummary {
  const l = JSON.parse(json) as { name?: string; seed?: number; land?: { landform?: string } | null };
  return {
    name: l.name || "Layout",
    savedAt: Date.now(),
    day: 0,
    people: 0,
    households: 0,
    buildings: 0,
    clock: 0,
    traffic: false,
    landform: Math.max(0, LANDFORMS.indexOf(l.land?.landform ?? "Flat")),
    kind: "blank",
    seed: l.seed ?? 0,
  };
}

self.onmessage = async (e: MessageEvent<ToWorker>) => {
  try {
    await ready;
    const m = e.data;
    const start = performance.now();
    switch (m.type) {
      case "init":
        sim?.free();
        sim =
          m.kind === "blank"
            ? Sim.blank_land(m.seed, m.landform ?? 0)
            : m.kind === "demo"
              ? Sim.demo_land(m.seed, m.landform ?? 0)
              : new Sim(m.seed);
        sendNetwork(false);
        post({ type: "policies", values: JSON.parse(sim.policies_json()) });
        sendState(start);
        break;
      case "save": {
        if (!sim) break;
        const summary: SaveSummary = {
          ...m.summary,
          day: sim.day(),
          people: sim.people(),
          households: sim.households(),
          buildings: sim.buildings().length / BUILDING_STRIDE,
        };
        const bytes = sim.save(JSON.stringify(summary));
        post({ type: "saved", key: m.key, summary, bytes }, [bytes.buffer]);
        break;
      }
      case "load": {
        // Read the file before letting the old city go: a bad file leaves
        // it as it was. A layout file (JSON) builds its town on day 0.
        const layout = m.bytes[0] === 0x7b ? new TextDecoder().decode(m.bytes) : undefined;
        const next = layout ? Sim.from_layout(layout) : Sim.load(m.bytes);
        sim?.free();
        sim = next;
        const summary = layout ? layoutSummary(layout) : (JSON.parse(Sim.save_label(m.bytes) || "{}") as SaveSummary);
        post({ type: "loaded", summary });
        sendNetwork(false);
        post({ type: "policies", values: JSON.parse(sim.policies_json()) });
        // Saves keep no trips: today's are planned again to show them,
        // without changing what happens next.
        sendState(start, summary.traffic ? (s) => s.replay_today() : undefined);
        break;
      }
      case "layout": {
        if (!sim) break;
        post({ type: "layout", name: m.name, json: sim.layout_json(m.name) });
        break;
      }
      case "drawShape":
        sendNetwork(true, sim?.draw_shape(m.shape, new Float32Array(m.points), m.kind) ?? false);
        break;
      case "street":
        sendNetwork(true, sim?.set_street(m.a, m.b, m.kind) ?? false);
        break;
      case "signal":
        // A junction that cannot hold lights (fewer than three streets) is
        // left as it was.
        sendNetwork(true, (sim?.toggle_signal(m.node) ?? -1) >= 0);
        break;
      case "undo":
        sendNetwork(true, sim?.undo() ?? false);
        break;
      case "addLine":
        // False when the line needs two different stops its vehicles can
        // reach along the streets.
        sendNetwork(true, sim?.add_line(m.vehicle, new Uint32Array(m.stops), m.headway) ?? false);
        break;
      case "linePath":
        post({ type: "linePath", key: m.key, path: Array.from(sim?.line_path(m.vehicle, new Uint32Array(m.stops)) ?? []) });
        break;
      case "placeStation":
        sendNetwork(true, (sim?.place_station(m.vehicle, m.node) ?? -1) >= 0);
        break;
      case "placeStationAt":
        sendNetwork(true, (sim?.place_station_at(m.vehicle, m.x, m.y) ?? -1) >= 0);
        break;
      case "stationSite":
        post({ type: "stationSite", key: m.key, site: Array.from(sim?.station_site(m.vehicle, m.x, m.y) ?? []) });
        break;
      case "removeStation":
        sendNetwork(true, sim?.remove_station(m.index) ?? false);
        break;
      case "removeLine":
        sendNetwork(true, sim?.remove_line(m.index) ?? false);
        break;
      case "grow":
        for (let d = 0; d < m.days; d++) sim?.grow_day();
        sendState(start);
        break;
      case "traffic":
        // Today again, on streets that just changed.
        sendState(start, (s) => s.rerun_today());
        break;
      case "day":
        // Overnight growth, then the new day's traffic.
        sendState(start, (s) => s.live_day());
        break;
      case "movers": {
        if (!sim) break;
        // One pace for every mode, so relative speeds stay real.
        sim.set_slow_motion(m.slow);
        const cars = sim.cars_at(m.t, m.day);
        const transit = sim.transit_at(m.t);
        const people = sim.people_at(m.t, m.day);
        const lights = sim.signal_lights(m.t, m.day);
        post({ type: "movers", t: m.t, cars, transit, people, lights }, [
          cars.buffer,
          transit.buffer,
          people.buffer,
          lights.buffer,
        ]);
        break;
      }
      case "inspectLot": {
        if (!sim) break;
        const lot = sim.lot_at(m.x, m.y);
        if (lot < 0) {
          post({ type: "lot", outline: [], report: null });
          break;
        }
        post({ type: "lot", outline: Array.from(sim.lot_outline(lot)), report: JSON.parse(sim.lot_report(lot)) });
        break;
      }
      case "park": {
        if (!sim) break;
        const ok = sim.set_park_at(m.x, m.y, m.on);
        const buildings = sim.buildings();
        const parks = sim.parks();
        const lots = sim.lots();
        post({ type: "land", buildings, parks, lots, ok, budget: JSON.parse(sim.budget_json()) }, [buildings.buffer, parks.buffer, lots.buffer]);
        break;
      }
      case "parkStroke": {
        if (!sim) break;
        // In order, and again while it still spreads: a stroke drawn
        // toward a park fills back from where it meets it. Painting only
        // takes empty lots and open ground: it never knocks anything down.
        let ok = false;
        for (let pass = 0; pass < 4; pass++) {
          let changed = false;
          for (let i = 0; i + 1 < m.points.length; i += 2) {
            const [x, y] = [m.points[i], m.points[i + 1]];
            changed = (m.on ? sim.paint_park_at(x, y) : sim.set_park_at(x, y, false)) || changed;
          }
          ok ||= changed;
          if (!changed || !m.on) break;
        }
        const buildings = sim.buildings();
        const parks = sim.parks();
        const lots = sim.lots();
        post({ type: "land", buildings, parks, lots, ok, budget: JSON.parse(sim.budget_json()) }, [buildings.buffer, parks.buffer, lots.buffer]);
        break;
      }
      case "public": {
        if (!sim) break;
        const here = sim.public_at(m.x, m.y);
        const ok = sim.set_public_at(m.x, m.y, here === m.kind ? 0 : m.kind);
        const buildings = sim.buildings();
        const parks = sim.parks();
        const lots = sim.lots();
        post({ type: "land", buildings, parks, lots, ok, budget: JSON.parse(sim.budget_json()) }, [buildings.buffer, parks.buffer, lots.buffer]);
        break;
      }
      case "policy":
        if (!sim?.set_policy(m.name, m.value)) throw new Error(`unknown policy ${m.name}`);
        post({ type: "policies", values: JSON.parse(sim.policies_json()) });
        break;
    }
  } catch (err) {
    post({ type: "error", message: String(err) });
  }
};
