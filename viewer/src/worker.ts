// Runs the simulation off the main thread so the view stays smooth.
import init, { Sim } from "../pkg/lc_wasm.js";
import type { FromWorker, ToWorker } from "./protocol";

let sim: Sim | undefined;
const ready = init();

function post(msg: FromWorker, transfer: Transferable[] = []) {
  (self as unknown as Worker).postMessage(msg, transfer);
}

function sendNetwork(edit: boolean) {
  if (!sim) return;
  const positions = sim.node_positions();
  const streets = sim.streets();
  post(
    {
      type: "network",
      positions,
      streets,
      lines: JSON.parse(sim.lines_json()),
      drawn: JSON.parse(sim.drawn_lines_json()),
      canUndo: sim.can_undo(),
      editable: sim.editable(),
      worldSize: sim.world_size(),
      edit,
    },
    [positions.buffer, streets.buffer],
  );
}

/** `run` drives a day of traffic and returns its summary as JSON. */
function sendState(start: number, run?: (sim: Sim) => string) {
  if (!sim) return;
  const traffic = run ? { stats: JSON.parse(run(sim)), volume: sim.link_volume() } : undefined;
  const buildings = sim.buildings();
  const msg: FromWorker = {
    type: "state",
    day: sim.day(),
    households: sim.households(),
    people: sim.people(),
    buildings,
    budget: JSON.parse(sim.budget_json()),
    traffic,
    ms: performance.now() - start,
  };
  const transfer: Transferable[] = [buildings.buffer];
  if (traffic) transfer.push(traffic.volume.buffer);
  post(msg, transfer);
}

self.onmessage = async (e: MessageEvent<ToWorker>) => {
  try {
    await ready;
    const m = e.data;
    const start = performance.now();
    switch (m.type) {
      case "init":
        sim?.free();
        sim = m.blank ? Sim.blank(m.seed) : new Sim(m.seed);
        sendNetwork(false);
        post({ type: "policies", values: JSON.parse(sim.policies_json()) });
        sendState(start);
        break;
      case "draw":
        sim?.draw_street(m.from[0], m.from[1], m.to[0], m.to[1], m.kind);
        sendNetwork(true);
        break;
      case "street":
        sim?.set_street(m.a, m.b, m.kind);
        sendNetwork(true);
        break;
      case "undo":
        sim?.undo();
        sendNetwork(true);
        break;
      case "addLine":
        if (!sim?.add_line(m.vehicle, new Uint32Array(m.stops), m.headway)) {
          throw new Error("a line needs at least two different stops");
        }
        sendNetwork(true);
        break;
      case "removeLine":
        sim?.remove_line(m.index);
        sendNetwork(true);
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
        const cars = sim.cars_at(m.t);
        const transit = sim.transit_at(m.t);
        post({ type: "movers", t: m.t, cars, transit }, [cars.buffer, transit.buffer]);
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
