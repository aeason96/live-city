import { STRIDE as BUILDING_STRIDE } from "./buildings";
import { CityScene } from "./scene";
import { Editor } from "./editor";
import type { FromWorker, ToWorker } from "./protocol";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const view = new CityScene($<HTMLCanvasElement>("view"));
const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
const send = (m: ToWorker) => worker.postMessage(m);

const play = $<HTMLButtonElement>("play");
const playMini = $<HTMLButtonElement>("play-mini");
const trafficBtn = $<HTMLButtonElement>("traffic");
const showTraffic = $<HTMLButtonElement>("show-traffic");
const showLines = $<HTMLButtonElement>("show-lines");
const status = $("status");
const editor = new Editor(view, $<HTMLCanvasElement>("view"), (m) => {
  if (busy) return false;
  setBusy(true);
  send(m);
  return true;
});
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
    showPlaying();
    setBusy(false);
    return;
  }
  if (m.type === "movers") {
    view.setMovers(m.cars, m.transit);
    $("movers").textContent = `${fmt.format(m.cars.length / 5)} cars`;
    moversPending = false;
    return;
  }
  if (m.type === "network") {
    if (!m.edit) view.setWorld(m.worldSize, m.terrain);
    if (m.edit) {
      // Edge numbers changed: the last traffic day no longer applies.
      volume = undefined;
      view.colorStreets(undefined);
      replayBox.disabled = true;
      replaying = false;
      replayPlay.textContent = "▶";
      view.setMovers(new Float32Array(), new Float32Array());
      $("congestion").textContent = "–";
    }
    view.setNetwork(m.positions, m.streets, m.lines, m.heights, m.bridges);
    editor.setNetwork(m.positions, m.streets, m.drawn, m.canUndo, m.editable);
    setBusy(false);
    return;
  }
  if (m.type === "policies") {
    showPolicies(m.values);
    return;
  }
  $("day").textContent = String(m.day);
  $("households").textContent = fmt.format(m.households);
  $("mini").textContent = `Day ${m.day} · ${fmt.format(m.households)} households`;
  $("people").textContent = fmt.format(m.people);
  $("buildings").textContent = fmt.format(m.buildings.length / BUILDING_STRIDE);
  const bal = m.budget.balance;
  $("budget").textContent = `${bal < 0 ? "−" : "+"}${fmt.format(Math.abs(bal))}`;
  view.setBuildings(m.buildings);
  if (m.traffic) {
    volume = m.traffic.volume;
    const s = m.traffic.stats;
    $("congestion").textContent = `${s.congestion_index.toFixed(2)}×`;
    status.textContent = `Traffic day: ${fmt.format(s.trips)} trips, ${fmt.format(s.car_trips)} by car, ${s.mean_car_minutes.toFixed(1)} min average drive (${(m.ms / 1000).toFixed(1)} s)`;
    view.colorStreets(layers.traffic ? volume : undefined);
    replayBox.disabled = false;
    requestMovers();
  } else {
    if (m.day > 0) status.textContent = `Day ${m.day} simulated in ${(m.ms / 1000).toFixed(1)} s`;
  }
  setBusy(false);
  if (playing) step();
};

function step() {
  setBusy(true);
  send({ type: "grow", days: 1 });
}

function showPlaying() {
  play.textContent = playing ? "⏸ Pause" : "▶ Grow";
  playMini.textContent = playing ? "⏸" : "▶";
  playMini.setAttribute("aria-label", playing ? "Pause" : "Grow");
}

play.onclick = playMini.onclick = () => {
  playing = !playing;
  showPlaying();
  if (playing && !busy) step();
};

// Small screens: the city panel and the policies fold away; the bar's
// buttons open one at a time, and touching the map closes them.
function openPanel(which?: "hud" | "side") {
  for (const p of ["hud", "side"] as const) {
    const open = p === which && !document.body.classList.contains(`open-${p}`);
    document.body.classList.toggle(`open-${p}`, open);
    $(`open-${p}`).setAttribute("aria-expanded", String(open));
  }
}
$("open-hud").onclick = () => openPanel("hud");
$("open-side").onclick = () => openPanel("side");
$("view").addEventListener("pointerdown", () => openPanel());

trafficBtn.onclick = () => {
  if (busy) return;
  playing = false;
  showPlaying();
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

// Keyboard camera: WASD or arrows move, Q/E turn, R/F zoom.
const held = new Set<string>();
const typing = () => {
  const el = document.activeElement;
  return el instanceof HTMLInputElement && el.type !== "range" ? true : el instanceof HTMLTextAreaElement;
};
window.addEventListener("keydown", (e) => {
  if (e.ctrlKey || e.metaKey || e.altKey || typing()) return;
  const k = e.key.toLowerCase();
  if (["w", "a", "s", "d", "q", "e", "r", "f", "arrowup", "arrowdown", "arrowleft", "arrowright"].includes(k)) {
    held.add(k);
    // Keys move the map, not a focused slider or list.
    e.preventDefault();
  }
});
window.addEventListener("keyup", (e) => held.delete(e.key.toLowerCase()));
window.addEventListener("blur", () => held.clear());
const axis = (plus: string[], minus: string[]) =>
  (plus.some((k) => held.has(k)) ? 1 : 0) - (minus.some((k) => held.has(k)) ? 1 : 0);

function tick(now: number) {
  const dt = (now - lastFrame) / 1000;
  lastFrame = now;
  if (held.size) {
    view.nudge(
      Math.min(0.1, dt),
      axis(["w", "arrowup"], ["s", "arrowdown"]),
      axis(["d", "arrowright"], ["a", "arrowleft"]),
      axis(["e"], ["q"]),
      axis(["r"], ["f"]),
    );
  }
  if (replaying) {
    clock = (clock + dt * Number(speed.value)) % 86400;
    showClock();
    requestMovers();
  }
  requestAnimationFrame(tick);
}
requestAnimationFrame(tick);
showClock();

// Map layers the player can switch off: they explain the city but can hide
// what is happening on the streets. Choices are remembered.
const layers = { traffic: false, lines: true, ...JSON.parse(localStorage.getItem("layers") ?? "{}") };
function applyLayers() {
  showTraffic.setAttribute("aria-pressed", String(layers.traffic));
  showLines.setAttribute("aria-pressed", String(layers.lines));
  view.colorStreets(layers.traffic ? volume : undefined);
  view.showLines(layers.lines);
  localStorage.setItem("layers", JSON.stringify(layers));
}
showTraffic.onclick = () => {
  layers.traffic = !layers.traffic;
  applyLayers();
};
showLines.onclick = () => {
  layers.lines = !layers.lines;
  applyLayers();
};
applyLayers();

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

const params = new URLSearchParams(location.search);
let seed = Number(params.get("seed") ?? 7);
const landSelect = $<HTMLSelectElement>("landform");
if (params.get("land") !== null) landSelect.value = params.get("land")!;
const LAND_HINTS = [
  "",
  " Rolling hills: streets climb, and bikes slow on the slopes.",
  " A river winds through: streets that cross it become bridges.",
  " Lakes everywhere: nothing is built on the water.",
  " Highlands: steep slopes stay open, so build in the valleys.",
  " A coast: the sea lies along one side.",
];
type CityKind = "blank" | "demo" | "classic";
let kind: CityKind = "blank";
const LAND_NAMES = ["flat land", "rolling hills", "a river valley", "lakes", "highlands", "a coast"];
function newCity(k: CityKind) {
  kind = k;
  playing = false;
  showPlaying();
  setBusy(true);
  editor.reset();
  const landform = Number(landSelect.value);
  status.textContent =
    k === "blank"
      ? "A blank map. Draw some streets, then press Grow and watch people move in." + LAND_HINTS[landform]
      : k === "demo"
        ? `A town laid out on ${LAND_NAMES[landform]}. Press Grow to watch it fill up, or keep drawing streets.`
        : "The classic flat demo grid. Press Grow to watch it fill up.";
  send({ type: "init", seed, kind: k, landform });
}
const reroll = () => (seed = (seed * 1103515245 + 12345) % 2147483647);
$("new-blank").onclick = () => newCity("blank");
// Every press lays out a different town.
$("new-demo").onclick = () => {
  reroll();
  newCity("demo");
};
landSelect.onchange = () => newCity(kind === "classic" ? "demo" : kind);
$("reroll").onclick = () => {
  reroll();
  newCity(kind === "classic" ? "demo" : kind);
};
// ?demo opens a generated town; ?demo=classic the old flat grid (for tests).
const demoParam = params.get("demo");
newCity(demoParam === null ? "blank" : demoParam === "classic" ? "classic" : "demo");
// Debug hook for automated screenshots: window.liveCity.grow(n).
(window as unknown as { liveCity: object }).liveCity = {
  grow: (days: number) => {
    setBusy(true);
    send({ type: "grow", days });
  },
  traffic: () => trafficBtn.click(),
  draw: (from: [number, number], to: [number, number], kind = 1) => send({ type: "draw", from, to, kind }),
  editor,
  at: (hours: number) => {
    clock = hours * 3600;
    showClock();
    requestMovers();
  },
  view,
};
