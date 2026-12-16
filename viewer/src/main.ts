import { STRIDE as BUILDING_STRIDE } from "./buildings";
import { CAR_STRIDE, PERSON_STRIDE, TRANSIT_STRIDE } from "./vehicles";
import { CityScene } from "./scene";
import { Editor } from "./editor";
import { decorate, icon } from "./icons";
import "@fontsource/archivo/500.css";
import "@fontsource/archivo/700.css";
import "@fontsource/archivo-black/400.css";
import type { FromWorker, ToWorker } from "./protocol";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const view = new CityScene($<HTMLCanvasElement>("view"));
const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
const send = (m: ToWorker) => worker.postMessage(m);

// Icons and tooltips on the HUD's buttons, before anything else reads them.
decorate();
const play = $<HTMLButtonElement>("play");
const showTraffic = $<HTMLButtonElement>("show-traffic");
const showLines = $<HTMLButtonElement>("show-lines");
const status = $("status");
/** Edits made while the simulation was busy, sent in order as soon as it is free. */
const edits: ToWorker[] = [];
const editor = new Editor(
  view,
  $<HTMLCanvasElement>("view"),
  (m) => {
    edits.push(m);
    flushEdits();
  },
  send,
);
function flushEdits() {
  if (busy || ahead || !edits.length) return;
  setBusy(true);
  send(edits.shift()!);
}
const fmt = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });

/** Shows a city number in the panel (by id) and on the top bar's chips. */
function setStat(key: string, text: string, trend?: "up" | "down") {
  $(key).textContent = text;
  for (const el of document.querySelectorAll<HTMLElement>(`[data-stat="${key}"]`)) {
    el.textContent = text;
    el.classList.toggle("up", trend === "up");
    el.classList.toggle("down", trend === "down");
  }
}

/** A range input's filled part, for browsers that style it by `--p`. */
function fill(input: HTMLInputElement) {
  const min = Number(input.min || 0);
  const max = Number(input.max || 100);
  input.style.setProperty("--p", `${((Number(input.value) - min) / (max - min || 1)) * 100}%`);
}

let playing = false;
let busy = true;
let volume: Uint32Array | undefined;
/** The current day's traffic has been simulated and can be shown. */
let haveDay = false;
/** The clock waits at midnight while the worker builds the next day. */
let waitingDay = false;
/** How long after the last edit today's trips are re-planned (see replanSoon). */
const REPLAN_DELAY_MS = 1500;
let replanTimer: ReturnType<typeof setTimeout> | undefined;
/** Streets changed while running and today's trips are not yet re-planned. */
let replanDue = false;
/**
 * The day runs on without a break: in the evening the worker already
 * works out the next day (`ahead`), which is kept (`pending`) until the
 * clock reaches midnight and then shown straight away, while the evening's
 * late trips carry on past midnight.
 */
let ahead = false;
type State = Extract<FromWorker, { type: "state" }>;
let pending: State | undefined;
/** A state still on its way from a city that was since replaced. */
let dropNextState = false;
/** When the worker starts on the next day. */
const AHEAD_AT = 20 * 3600;

function setBusy(b: boolean) {
  busy = b;
}

worker.onmessage = (e: MessageEvent<FromWorker>) => {
  handle(e.data);
  // Whatever just finished, a waiting edit may go now.
  flushEdits();
};

function handle(m: FromWorker) {
  if (m.type === "error") {
    status.textContent = `Error: ${m.message}`;
    playing = false;
    waitingDay = false;
    ahead = false;
    pending = undefined;
    showPlaying();
    setBusy(false);
    return;
  }
  if (m.type === "movers") {
    view.setMovers(m.cars, m.transit, m.people, m.lights);
    let cycling = 0;
    for (let i = 4; i < m.people.length; i += PERSON_STRIDE) cycling += m.people[i];
    const walking = m.people.length / PERSON_STRIDE - cycling;
    const out = [
      [walking, "walking"],
      [cycling, "cycling"],
      [m.cars.length / CAR_STRIDE, "driving"],
      [m.transit.length / TRANSIT_STRIDE, "buses and trams"],
    ].filter(([n]) => (n as number) > 0);
    $("movers").textContent = out.length ? out.map(([n, what]) => `${fmt.format(n as number)} ${what}`).join(" · ") : "streets quiet";
    moversPending = false;
    return;
  }
  if (m.type === "network") {
    if (!m.edit) view.setWorld(m.worldSize, m.terrain);
    if (m.edit && pending) {
      // Edited in the evening with tomorrow already worked out: the
      // evening's trips no longer fit the streets, so work tomorrow out
      // again on the new ones and carry on to midnight.
      pending = undefined;
      view.setMovers(new Float32Array(), new Float32Array());
      view.setNetwork(m.positions, m.streets, m.lines, m.heights, m.bridges, m.signals, m.stations);
      editor.setNetwork(m.positions, m.streets, m.drawn, m.canUndo, m.editable, m.edit, m.ok, m.signals, m.stations);
      setBusy(false);
      ahead = true;
      send({ type: "traffic" });
      return;
    }
    if (m.edit) {
      // Edge numbers changed: the last traffic day no longer applies.
      volume = undefined;
      haveDay = false;
      view.colorStreets(undefined);
      view.setMovers(new Float32Array(), new Float32Array());
      view.setTimeOfDay(86400);
      setStat("congestion", "–");
    }
    view.setNetwork(m.positions, m.streets, m.lines, m.heights, m.bridges, m.signals, m.stations);
    editor.setNetwork(m.positions, m.streets, m.drawn, m.canUndo, m.editable, m.edit, m.ok, m.signals, m.stations);
    setBusy(false);
    // Running when the streets changed: re-plan the rest of today on them,
    // once the player pauses drawing.
    if (m.edit && playing && !fast()) replanSoon();
    return;
  }
  if (m.type === "linePath") {
    editor.routePreview(m.key, m.path);
    return;
  }
  if (m.type === "policies") {
    showPolicies(m.values);
    return;
  }
  if (dropNextState) {
    dropNextState = false;
    return;
  }
  if (ahead) {
    ahead = false;
    if (!waitingDay) {
      // Tomorrow is ready; today still has hours to run.
      pending = m;
      return;
    }
    // The clock got to midnight first and has been waiting.
    clock = 0;
  }
  applyState(m);
}

function applyState(m: State) {
  setStat("day", String(m.day));
  setStat("households", fmt.format(m.households));
  today = { day: m.day, households: m.households };
  showClock();
  setStat("people", fmt.format(m.people));
  setStat("buildings", fmt.format(m.buildings.length / BUILDING_STRIDE));
  const bal = m.budget.balance;
  setStat("budget", `${bal < 0 ? "−" : "+"}${fmt.format(Math.abs(bal))}`, bal < 0 ? "down" : bal > 0 ? "up" : undefined);
  // On a running day, today's new buildings go up as the clock runs.
  // Those put up overnight carry yesterday's day number.
  view.setBuildings(m.buildings, m.traffic ? m.day - 1 : -1);
  if (m.traffic) {
    volume = m.traffic.volume;
    const s = m.traffic.stats;
    setStat("congestion", `${s.congestion_index.toFixed(2)}×`, s.congestion_index > 1.5 ? "down" : undefined);
    // The day's numbers go in the city panel only, not up on the map;
    // any "overnight…" toast goes away.
    status.textContent = "";
    $("status-copy").textContent = `${fmt.format(s.trips)} trips today, ${fmt.format(s.car_trips)} by car, ${s.mean_car_minutes.toFixed(1)} min average drive (worked out in ${(m.ms / 1000).toFixed(1)} s)`;
    view.colorStreets(layers.traffic ? volume : undefined);
    haveDay = true;
    waitingDay = false;
    lastFrame = performance.now();
    requestMovers();
  } else {
    haveDay = false;
    view.setMovers(new Float32Array(), new Float32Array());
    view.setTimeOfDay(86400);
    if (m.day > 0) status.textContent = `Day ${m.day} grown in ${(m.ms / 1000).toFixed(1)} s`;
  }
  setBusy(false);
  if (headStart) {
    continueHeadStart(m.day, m.households);
    return;
  }
  if (playing && fast()) growOnly();
  else if (playing && !haveDay) nextDay();
}

/**
 * The demo city starts this many days in, so there is a town to look at.
 * The days are grown in small steps on the worker (growth only, no
 * traffic) while a progress card shows how far it has got.
 */
const DEMO_START_DAY = 50;
const HEAD_START_STEP = 2;
/** Day the city is being grown to; 0 when not growing ahead. */
let headStart = 0;
const LOADING_NOTES = [
  [0, "Laying out streets…"],
  [5, "The first families move in…"],
  [15, "Shops open where people walk past…"],
  [25, "Offices and workshops follow the workers…"],
  [38, "Land values rise near the busy corners…"],
] as const;

function continueHeadStart(day: number, households: number) {
  $("loading-day").textContent = String(day);
  $("loading-bar").style.width = `${(100 * day) / headStart}%`;
  $("loading-note").textContent = [...LOADING_NOTES].reverse().find(([d]) => day >= d)![1];
  if (day < headStart) {
    setBusy(true);
    send({ type: "grow", days: Math.min(HEAD_START_STEP, headStart - day) });
    return;
  }
  headStart = 0;
  showOverlay("loading", false);
  status.textContent = `Day ${day}: ${fmt.format(households)} households live here, and their day is under way. Pause any time, or keep building.`;
  // A grown city starts running, so there is something to watch at once.
  setPlaying(true);
}

/** "Growth only": days pass as fast as the worker can grow them. */
const fast = () => speed.value === "fast";

function growOnly() {
  if (ahead) return;
  // Tomorrow was already built; growth carries on from there.
  if (pending) {
    applyState(pending);
    pending = undefined;
    return;
  }
  setBusy(true);
  send({ type: "grow", days: 1 });
}

/** Midnight: the city grows a day, then everyone's trips are planned and
 * driven, and the clock runs through them. */
function nextDay() {
  if (pending) {
    // Worked out in the evening: midnight passes without a pause.
    const m = pending;
    pending = undefined;
    clock = Math.max(0, clock - 86400);
    applyState(m);
    return;
  }
  if (ahead) {
    // Still working tomorrow out: wait at midnight for it.
    waitingDay = true;
    clock = 0;
    showClock();
    status.textContent = "Overnight: building, moving in, planning tomorrow's trips…";
    return;
  }
  if (busy) return;
  waitingDay = true;
  clock = 0;
  showClock();
  setBusy(true);
  status.textContent = "Overnight: building, moving in, planning tomorrow's trips…";
  send({ type: "day" });
}

/**
 * Re-planning the day takes the simulation a second or more, and edits wait
 * for it. So while the player keeps drawing, wait: the day is re-planned
 * once, REPLAN_DELAY_MS after the last edit, and each street goes in at once.
 */
function replanSoon() {
  waitingDay = true;
  replanDue = true;
  status.textContent = "Streets changed: today's trips are re-planned when you pause drawing.";
  clearTimeout(replanTimer);
  replanTimer = setTimeout(() => {
    replanTimer = undefined;
    // Paused meanwhile: re-planned when the clock runs again.
    if (!replanDue || !playing || fast()) return;
    // Still busy with an edit, or more are queued: wait for them too.
    if (busy || edits.length) replanSoon();
    else replanToday();
  }, REPLAN_DELAY_MS);
}

/** Today's trips again, on streets that just changed. */
function replanToday() {
  clearTimeout(replanTimer);
  replanTimer = undefined;
  replanDue = false;
  waitingDay = true;
  setBusy(true);
  status.textContent = "Re-planning today's trips on the new streets…";
  send({ type: "traffic" });
}

function showPlaying() {
  play.innerHTML = icon(playing ? "pause" : "play");
  play.classList.toggle("playing", playing);
  play.setAttribute("aria-label", playing ? "Pause" : "Run");
  play.dataset.tip = playing
    ? "Pause the city (Space)"
    : "Run the city: it grows overnight and its people travel through each day (Space)";
}

function setPlaying(on: boolean) {
  playing = on;
  showPlaying();
  lastFrame = performance.now();
  if (!on || busy) return;
  if (fast()) growOnly();
  else if (replanDue) replanToday();
  else if (!haveDay) nextDay();
}

play.onclick = () => setPlaying(!playing);
window.addEventListener("keydown", (e) => {
  const t = e.target;
  if (e.key !== " " || e.ctrlKey || e.metaKey || e.altKey) return;
  if (t instanceof HTMLButtonElement || t instanceof HTMLInputElement || t instanceof HTMLSelectElement) return;
  if (!$("start").hidden || !$("loading").hidden) return;
  e.preventDefault();
  setPlaying(!playing);
});

// The drawers: the city panel (left) and lines and policies (right). On
// wide screens they open side by side and are remembered; on small screens
// one opens at a time and touching the map closes it.
const small = matchMedia("(max-width: 760px), (max-height: 520px)");
function setPanel(p: "hud" | "side", open: boolean) {
  document.body.classList.toggle(`open-${p}`, open);
  $(`open-${p}`).setAttribute("aria-expanded", String(open));
}
function openPanel(which?: "hud" | "side") {
  for (const p of ["hud", "side"] as const) {
    const isOpen = document.body.classList.contains(`open-${p}`);
    if (p === which) setPanel(p, !isOpen);
    else if (small.matches) setPanel(p, false);
  }
  if (!small.matches) {
    localStorage.setItem(
      "panels",
      JSON.stringify({ hud: document.body.classList.contains("open-hud"), side: document.body.classList.contains("open-side") }),
    );
  }
}
$("open-hud").onclick = () => openPanel("hud");
$("open-side").onclick = () => openPanel("side");
$("view").addEventListener("pointerdown", () => small.matches && openPanel());
{
  const saved = JSON.parse(localStorage.getItem("panels") ?? "null") as { hud: boolean; side: boolean } | null;
  const wide = !small.matches;
  setPanel("hud", wide && (saved?.hud ?? true));
  setPanel("side", wide && (saved?.side ?? window.innerWidth >= 1100));
}

// Drawers stop short of the dock, however tall the dock is.
const dock = $("tools");
new ResizeObserver(() =>
  document.documentElement.style.setProperty("--dock-h", `${dock.offsetHeight + 22}px`),
).observe(dock);

// Status messages show as a toast under the top bar, then fade; one that
// ends in "…" (work under way) stays until the next. The city panel keeps
// the last one.
let statusTimer = 0;
new MutationObserver(() => {
  const text = status.textContent ?? "";
  if (!text) return;
  $("status-copy").textContent = text;
  status.classList.remove("quiet");
  clearTimeout(statusTimer);
  if (!text.endsWith("…")) statusTimer = window.setTimeout(() => status.classList.add("quiet"), 7000);
}).observe(status, { childList: true, characterData: true, subtree: true });

// The day's clock, in simulated seconds since midnight. While running it
// sweeps through the recorded day; at midnight the next day is built.
const slider = $<HTMLInputElement>("time");
const speed = $<HTMLSelectElement>("speed");
let clock = 0;
let moversPending = false;
let today = { day: 0, households: 0 };
let lastFrame = performance.now();

function showClock() {
  const h = Math.floor(clock / 3600);
  const min = Math.floor((clock % 3600) / 60);
  const time = `${String(h).padStart(2, "0")}:${String(min).padStart(2, "0")}`;
  $("clock").textContent = time;
  $("top-day").textContent = String(today.day);
  $("top-clock").textContent = time;
  $("clockbox").style.setProperty("--day", `${(Math.min(clock, 86400) / 864).toFixed(2)}%`);
  slider.value = String(Math.floor(clock));
  fill(slider);
  if (haveDay) view.setTimeOfDay(clock);
}

/**
 * At a fast clock, real speeds would flash people and cars across town in
 * a blink. Each trip is shown leaving on time but moving this many times
 * slower, so on screen things move at about 5 times real speed. Every mode
 * (walking, cycling, cars, buses, trams, metro) gets the same factor, set
 * once in the simulation, so they keep their real speeds relative to one
 * another. Trips then last that many times longer, so only one trip in
 * that many is shown: the numbers on the street stay the real ones.
 */
const MOTION_SPEED = 5;
const MAX_SLOW = 120;
function slowMotion() {
  return Math.min(MAX_SLOW, Math.max(1, Number(speed.value) / MOTION_SPEED));
}

/** Late night, when the streets are nearly empty, the clock runs faster. */
function nightFactor(t: number) {
  const night = t < 5.5 * 3600 || t >= 22.5 * 3600;
  return night ? Math.max(1, 3600 / Number(speed.value)) * 2 : 1;
}

function requestMovers() {
  if (moversPending || busy || !haveDay) return;
  moversPending = true;
  send({ type: "movers", t: clock * 1000, slow: slowMotion(), day: today.day });
}

/** In the evening, start on tomorrow so midnight passes without a pause. */
function lookAhead() {
  if (ahead || pending || busy || clock < AHEAD_AT) return;
  ahead = true;
  send({ type: "day" });
}

function showMotionNote() {
  const slow = slowMotion();
  $("motion-note").textContent =
    fast() || slow <= 1 ? "" : `Everything on the streets moves ${Math.round(slow)}× slower than the clock so you can follow it.`;
}
showMotionNote();

// Speed buttons (1×, 2×, 3×) drive the hidden select the clock reads.
const speedBox = $("speeds");
const SPEED_TIPS: Record<string, string> = { "300": "5 game minutes a second", "1200": "20 game minutes a second", "6000": "100 game minutes a second" };
for (const o of speed.options) {
  const b = document.createElement("button");
  b.textContent = o.textContent;
  b.dataset.speed = o.value;
  b.setAttribute("role", "radio");
  b.setAttribute("aria-label", `Speed ${o.textContent}: ${SPEED_TIPS[o.value] ?? ""}`);
  b.onclick = () => {
    speed.value = o.value;
    speed.dispatchEvent(new Event("change"));
  };
  speedBox.appendChild(b);
}
function showSpeed() {
  for (const b of speedBox.querySelectorAll<HTMLButtonElement>("button")) {
    b.setAttribute("aria-checked", String(b.dataset.speed === speed.value));
  }
}
showSpeed();
speed.onchange = () => {
  showSpeed();
  showMotionNote();
  // Leaving "growth only" while running: pick the day back up at midnight.
  if (playing) setPlaying(true);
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
  const dt = Math.max(0, now - lastFrame) / 1000;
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
  if (playing && !fast() && !waitingDay && haveDay) {
    clock += Math.min(dt, 0.25) * Number(speed.value) * nightFactor(clock);
    if (clock >= 86400) {
      nextDay();
    } else {
      lookAhead();
      showClock();
      requestMovers();
    }
  }
  requestAnimationFrame(tick);
}
requestAnimationFrame(tick);
showClock();

// Map layers the player can switch off: they explain the city but can hide
// what is happening on the streets. Choices are remembered.
const layers = { traffic: false, lines: false, ...JSON.parse(localStorage.getItem("layers") ?? "{}") };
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

// Policy levers: [key, label, min, max, step, format], shown in groups.
const LEVER_GROUPS: [string, string[]][] = [
  ["Getting around", ["transit_fare", "parking_price", "fuel_tax_per_hour"]],
  ["Building rules", ["max_floors", "max_far", "max_lot_coverage", "parking_per_home", "parking_per_100m2_commercial"]],
  ["Taxes", ["building_tax_rate", "land_tax_rate"]],
];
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
const groupOf = new Map<string, HTMLElement>();
for (const [title, keys] of LEVER_GROUPS) {
  const g = document.createElement("div");
  g.className = "policy-group";
  const h = document.createElement("h3");
  h.textContent = title;
  g.appendChild(h);
  policyList.appendChild(g);
  for (const k of keys) groupOf.set(k, g);
}
for (const [key, label, min, max, stepSize, format] of LEVERS) {
  const div = document.createElement("div");
  div.className = "policy";
  div.innerHTML = `<label>${label}<output></output></label><input type="range" min="${min}" max="${max}" step="${stepSize}" />`;
  const input = div.querySelector("input")!;
  const out = div.querySelector("output")!;
  input.oninput = () => {
    out.textContent = format(Number(input.value));
    fill(input);
  };
  input.onchange = () => send({ type: "policy", name: key, value: Number(input.value) });
  outputs.set(key, [input, out]);
  // A lever not in any group still shows, at the end.
  (groupOf.get(key) ?? policyList).appendChild(div);
}
function showPolicies(values: Record<string, number>) {
  for (const [key, , , , , format] of LEVERS) {
    const [input, out] = outputs.get(key)!;
    const v = values[key];
    if (v === undefined) continue;
    input.value = String(v);
    out.textContent = format(v);
    fill(input);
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
function newCity(k: CityKind, grown = k === "demo") {
  kind = k;
  playing = false;
  waitingDay = false;
  replanDue = false;
  clearTimeout(replanTimer);
  haveDay = false;
  // A next day still being worked out belongs to the old city.
  dropNextState = ahead;
  ahead = false;
  pending = undefined;
  volume = undefined;
  clock = 0;
  showClock();
  showPlaying();
  setBusy(true);
  edits.length = 0;
  editor.reset();
  const landform = Number(landSelect.value);
  status.textContent =
    k === "blank"
      ? "A blank map. Draw some streets, then press Run and watch people move in." + LAND_HINTS[landform]
      : k === "demo"
        ? `A town laid out on ${LAND_NAMES[landform]}. Press Run to watch it fill up and come to life, or keep drawing streets.`
        : "The classic flat demo grid. Press Run to watch it fill up and come to life.";
  send({ type: "init", seed, kind: k, landform });
  headStart = grown ? DEMO_START_DAY : 0;
  if (grown) {
    $("loading-of").textContent = String(DEMO_START_DAY);
    $("loading-day").textContent = "0";
    $("loading-bar").style.width = "0%";
    $("loading-note").textContent = LOADING_NOTES[0][1];
    showOverlay("loading", true);
  }
}

// Start menu and loading card: full-screen layers over the map. While one
// is up the HUD steps back.
function showOverlay(id: "start" | "loading", on: boolean) {
  $(id).hidden = !on;
  document.body.classList.toggle(`${id}-open`, on);
}
const chips = $("land-chips");
for (const o of landSelect.options) {
  const b = document.createElement("button");
  b.textContent = o.textContent;
  b.dataset.land = o.value;
  b.setAttribute("role", "radio");
  b.onclick = () => {
    landSelect.value = o.value;
    showLandChips();
    // The land behind the menu changes to match.
    newCity("blank");
  };
  chips.appendChild(b);
}
function showLandChips() {
  for (const b of chips.querySelectorAll<HTMLButtonElement>("button")) {
    b.setAttribute("aria-checked", String(b.dataset.land === landSelect.value));
  }
}
for (const el of document.querySelectorAll<HTMLElement>(".choice-art")) el.innerHTML = icon(el.dataset.art ?? "");
function openStart() {
  setPlaying(false);
  showLandChips();
  showOverlay("start", true);
  $("start-demo").focus();
}
$("start-blank").onclick = () => {
  showOverlay("start", false);
  newCity("blank");
};
$("start-demo").onclick = () => {
  showOverlay("start", false);
  newCity("demo");
};
$("open-start").onclick = () => {
  if (small.matches) openPanel();
  openStart();
};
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
// ?demo opens a generated town on day 0 (?demo=classic the old flat grid)
// and ?blank a blank map, both without the start menu (for tests).
const demoParam = params.get("demo");
newCity(demoParam === null ? "blank" : demoParam === "classic" ? "classic" : "demo", false);
if (demoParam === null && params.get("blank") === null) openStart();
// Debug hook for automated screenshots: window.liveCity.grow(n).
(window as unknown as { liveCity: object }).liveCity = {
  grow: (days: number) => {
    setBusy(true);
    send({ type: "grow", days });
  },
  traffic: () => replanToday(),
  run: (on: boolean) => setPlaying(on),
  draw: (from: [number, number], to: [number, number], kind = 1) =>
    send({ type: "drawShape", shape: 0, points: [...from, ...to], kind }),
  /** shape: 0 straight, 1 curve, 2 freeform, 3 circle; points as in protocol.ts. */
  drawShape: (shape: number, points: number[], kind = 1) => send({ type: "drawShape", shape, points, kind }),
  editor,
  at: (hours: number) => {
    clock = hours * 3600;
    showClock();
    requestMovers();
  },
  view,
};
