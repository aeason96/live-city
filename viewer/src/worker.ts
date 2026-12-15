// Runs the simulation off the main thread so the view stays smooth.
import init, { Sim } from "../pkg/lc_wasm.js";
import type { FromWorker, ToWorker } from "./protocol";

let sim: Sim | undefined;
const ready = init();

function post(msg: FromWorker, transfer: Transferable[] = []) {
  (self as unknown as Worker).postMessage(msg, transfer);
}

function sendState(start: number, withTraffic: boolean) {
  if (!sim) return;
  const traffic = withTraffic
    ? { stats: JSON.parse(sim.traffic_day()), volume: sim.link_volume() }
    : undefined;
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
      case "init": {
        sim?.free();
        sim = new Sim(m.seed);
        const positions = sim.node_positions();
        const streets = sim.streets();
        post({ type: "static", positions, streets, lines: JSON.parse(sim.lines_json()) }, [
          positions.buffer,
          streets.buffer,
        ]);
        post({ type: "policies", values: JSON.parse(sim.policies_json()) });
        sendState(start, false);
        break;
      }
      case "street": {
        if (!sim?.set_street(m.a, m.b, m.kind)) throw new Error("no street there");
        const streets = sim.streets();
        post({ type: "streets", streets }, [streets.buffer]);
        break;
      }
      case "grow":
        for (let d = 0; d < m.days; d++) sim?.grow_day();
        sendState(start, false);
        break;
      case "traffic":
        sendState(start, true);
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
