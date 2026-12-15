import { CityScene } from "./scene";
import type { FromWorker, ToWorker } from "./protocol";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const view = new CityScene($<HTMLCanvasElement>("view"));
const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
const send = (m: ToWorker) => worker.postMessage(m);

const play = $<HTMLButtonElement>("play");
const trafficBtn = $<HTMLButtonElement>("traffic");
const showTraffic = $<HTMLInputElement>("show-traffic");
const status = $("status");
const fmt = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });

let playing = false;
let busy = true;
let volume: Uint32Array | undefined;

function setBusy(b: boolean) {
  busy = b;
  trafficBtn.disabled = b;
}

worker.onmessage = (e: MessageEvent<FromWorker>) => {
  const m = e.data;
  if (m.type === "error") {
    status.textContent = `Error: ${m.message}`;
    playing = false;
    play.textContent = "▶ Grow";
    setBusy(false);
    return;
  }
  if (m.type === "movers") {
    view.setMovers(m.cars, m.transit);
    $("movers").textContent = `${fmt.format(m.cars.length / 4)} cars`;
    moversPending = false;
    return;
  }
  if (m.type === "streets") {
    view.setStreets(m.streets);
    status.textContent = "Street rebuilt. Run a traffic day to see how people adapt.";
    setBusy(false);
    return;
  }
  if (m.type === "policies") {
    showPolicies(m.values);
    return;
  }
  if (m.type === "static") {
    view.setStatic(m.positions, m.streets, m.lines);
    return;
  }
  $("day").textContent = String(m.day);
  $("households").textContent = fmt.format(m.households);
  $("people").textContent = fmt.format(m.people);
  $("buildings").textContent = fmt.format(m.buildings.length / 9);
  const bal = m.budget.balance;
  $("budget").textContent = `${bal < 0 ? "−" : "+"}${fmt.format(Math.abs(bal))}`;
  view.setBuildings(m.buildings);
  if (m.traffic) {
    volume = m.traffic.volume;
    const s = m.traffic.stats;
    $("congestion").textContent = `${s.congestion_index.toFixed(2)}×`;
    status.textContent = `Traffic day: ${fmt.format(s.trips)} trips, ${fmt.format(s.car_trips)} by car, ${s.mean_car_minutes.toFixed(1)} min average drive (${(m.ms / 1000).toFixed(1)} s)`;
    showTraffic.checked = true;
    view.colorStreets(volume);
    replayBox.disabled = false;
    requestMovers();
  } else {
    status.textContent = `Day ${m.day} simulated in ${(m.ms / 1000).toFixed(1)} s`;
  }
  setBusy(false);
  if (playing) step();
};

function step() {
  setBusy(true);
  send({ type: "grow", days: 1 });
}

play.onclick = () => {
  playing = !playing;
  play.textContent = playing ? "⏸ Pause" : "▶ Grow";
  if (playing && !busy) step();
};

trafficBtn.onclick = () => {
  if (busy) return;
  playing = false;
  play.textContent = "▶ Grow";
  setBusy(true);
  status.textContent = "Planning everyone's day and driving it…";
  send({ type: "traffic" });
};

// Replay of the last traffic day: a clock in simulated seconds since midnight.
const replayBox = $<HTMLFieldSetElement>("replay");
const replayPlay = $<HTMLButtonElement>("replay-play");
const slider = $<HTMLInputElement>("time");
const speed = $<HTMLSelectElement>("speed");
let clock = 5 * 3600;
let replaying = false;
let moversPending = false;
let lastFrame = performance.now();

function showClock() {
  const h = Math.floor(clock / 3600);
  const min = Math.floor((clock % 3600) / 60);
  $("clock").textContent = `${String(h).padStart(2, "0")}:${String(min).padStart(2, "0")}`;
  slider.value = String(Math.floor(clock));
}

function requestMovers() {
  if (moversPending || busy) return;
  moversPending = true;
  send({ type: "movers", t: clock * 1000 });
}

replayPlay.onclick = () => {
  replaying = !replaying;
  replayPlay.textContent = replaying ? "⏸" : "▶";
  lastFrame = performance.now();
};
slider.oninput = () => {
  clock = Number(slider.value);
  showClock();
  requestMovers();
};

function tick(now: number) {
  const dt = (now - lastFrame) / 1000;
  lastFrame = now;
  if (replaying) {
    clock = (clock + dt * Number(speed.value)) % 86400;
    showClock();
    requestMovers();
  }
  requestAnimationFrame(tick);
}
requestAnimationFrame(tick);
showClock();

showTraffic.onchange = () => view.colorStreets(showTraffic.checked ? volume : undefined);

// Street tool: pick a kind, then click streets to rebuild them.
let buildKind = -1;
const toolButtons = [...document.querySelectorAll<HTMLButtonElement>("#tools button")];
for (const b of toolButtons) {
  b.onclick = () => {
    buildKind = Number(b.dataset.kind);
    toolButtons.forEach((x) => x.classList.toggle("active", x === b));
    document.body.classList.toggle("building", buildKind >= 0);
  };
}
const canvas = $<HTMLCanvasElement>("view");
let downAt: [number, number] | undefined;
canvas.addEventListener("pointerdown", (e) => (downAt = [e.clientX, e.clientY]));
canvas.addEventListener("pointerup", (e) => {
  // A click, not the end of a drag.
  if (!downAt || Math.hypot(e.clientX - downAt[0], e.clientY - downAt[1]) > 5) return;
  if (buildKind < 0 || busy) return;
  const street = view.pickStreet(e.clientX, e.clientY);
  if (!street) return;
  setBusy(true);
  send({ type: "street", a: street[0], b: street[1], kind: buildKind });
});

// Policy levers: [key, label, min, max, step, format].
const LEVERS: [string, string, number, number, number, (v: number) => string][] = [
  ["transit_fare", "Transit fare", 0, 10, 0.5, (v) => `$${v.toFixed(2)}`],
  ["parking_price", "Parking charge per trip", 0, 15, 0.5, (v) => `$${v.toFixed(2)}`],
  ["fuel_tax_per_hour", "Fuel tax per driving hour", 0, 20, 1, (v) => `$${v.toFixed(0)}`],
  ["max_floors", "Height limit", 1, 30, 1, (v) => `${v} floors`],
  ["max_far", "Max floor area ratio", 0.5, 12, 0.5, (v) => v.toFixed(1)],
  ["max_lot_coverage", "Max lot coverage", 0.2, 1, 0.05, (v) => `${Math.round(v * 100)}%`],
  ["parking_per_home", "Parking spaces per home", 0, 3, 0.25, (v) => v.toFixed(2)],
  ["parking_per_100m2_commercial", "Parking per 100 m² commercial", 0, 5, 0.25, (v) => v.toFixed(2)],
  ["building_tax_rate", "Building tax (yearly)", 0, 0.05, 0.0025, (v) => `${(v * 100).toFixed(2)}%`],
  ["land_tax_rate", "Land value tax (yearly)", 0, 0.1, 0.005, (v) => `${(v * 100).toFixed(1)}%`],
];
const policyList = $("policy-list");
const outputs = new Map<string, [HTMLInputElement, HTMLOutputElement]>();
for (const [key, label, min, max, stepSize, format] of LEVERS) {
  const div = document.createElement("div");
  div.className = "policy";
  div.innerHTML = `<label>${label}<output></output></label><input type="range" min="${min}" max="${max}" step="${stepSize}" />`;
  const input = div.querySelector("input")!;
  const out = div.querySelector("output")!;
  input.oninput = () => (out.textContent = format(Number(input.value)));
  input.onchange = () => send({ type: "policy", name: key, value: Number(input.value) });
  outputs.set(key, [input, out]);
  policyList.appendChild(div);
}
function showPolicies(values: Record<string, number>) {
  for (const [key, , , , , format] of LEVERS) {
    const [input, out] = outputs.get(key)!;
    const v = values[key];
    if (v === undefined) continue;
    input.value = String(v);
    out.textContent = format(v);
  }
}

const seed = Number(new URLSearchParams(location.search).get("seed") ?? 7);
send({ type: "init", seed });
// Debug hook for automated screenshots: window.liveCity.grow(n).
(window as unknown as { liveCity: object }).liveCity = {
  grow: (days: number) => {
    setBusy(true);
    send({ type: "grow", days });
  },
  traffic: () => trafficBtn.click(),
  at: (hours: number) => {
    clock = hours * 3600;
    showClock();
    requestMovers();
  },
  view,
};
