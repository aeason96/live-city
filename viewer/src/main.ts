import { STRIDE as BUILDING_STRIDE } from "./buildings";
import { CAR_STRIDE, PERSON_STRIDE, TRANSIT_STRIDE } from "./vehicles";
import { CityScene } from "./scene";
import { Editor } from "./editor";
import { showLot } from "./lot";
import { limitChip, showLimits } from "./limits";
import { decorate, icon } from "./icons";
import "@fontsource/archivo/500.css";
import "@fontsource/archivo/700.css";
import "@fontsource/archivo-black/400.css";
import type { FromWorker, ToWorker } from "./protocol";
import { ago, deleteSave, fileName, isAutosave, listSaves, newSaveId, putSave, readSave } from "./saves";
import type { SaveEntry, SaveSummary } from "./saves";
import { canShareFiles, fromBase64, parseReport, recentLog, REPORT_VERSION, remember, reportFiles, toBase64 } from "./report";
import type { Report, ViewState } from "./report";

/** The commit the viewer was built from (vite.config.ts), for bug reports. */
declare const __COMMIT__: string;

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

/** Parks (and buildings) from the latest land edit, drawn once a frame: a drag paints many. */
let landLatest: { parks: Float32Array; buildings?: Float32Array } | undefined;
let landFrame = 0;
function drawLandSoon(parks: Float32Array, buildings?: Float32Array) {
  landLatest = { parks, buildings: buildings ?? landLatest?.buildings };
  if (landFrame) return;
  landFrame = requestAnimationFrame(() => {
    landFrame = 0;
    const l = landLatest;
    landLatest = undefined;
    if (!l) return;
    view.setParks(l.parks);
    if (l.buildings) view.setBuildings(l.buildings, buildingsToday);
  });
}

function handle(m: FromWorker) {
  if (m.type === "saved") {
    void stored(m.key, m.summary, m.bytes);
    return;
  }
  if (m.type === "layout") {
    const safe = m.name.replace(/[\\/:*?"<>|]+/g, " ").trim() || "City";
    downloadBlob(new Blob([m.json], { type: "application/json" }), `${safe} layout.json`);
    status.textContent = `Downloaded the layout of “${m.name}”: streets, stations, lines and policies as readable JSON.`;
    return;
  }
  if (m.type === "loaded") {
    cityLoaded(m.summary);
    return;
  }
  if (m.type === "error") {
    if (loadingFile) {
      loadingFile = false;
      playOnLoad = false;
      status.textContent = `Could not open the city: ${m.message}.`;
      setBusy(false);
      return;
    }
    remember("error", m.message);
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
    if (!m.edit && frameOpened) {
      // An opened city may lie anywhere on its land: look at it.
      frameOpened = false;
      view.lookAtStreets(m.positions, m.streets);
      // A bug report being opened: back to where its camera was.
      if (reportView) view.setCamera(reportView.camera.position, reportView.camera.target);
      reportView = undefined;
    }
    if (m.edit && pending) {
      // Edited in the evening with tomorrow already worked out: the
      // evening's trips no longer fit the streets, so work tomorrow out
      // again on the new ones and carry on to midnight.
      pending = undefined;
      view.setMovers(new Float32Array(), new Float32Array());
      view.setParkRecords(m.parks);
      if (landLatest) landLatest.parks = m.parks;
      editor.setParks(m.parks);
      view.setNetwork(m.positions, m.streets, m.lines, m.heights, m.bridges, m.signals, m.stations, m.ground);
      editor.setNetwork(m.positions, m.streets, m.drawn, m.canUndo, m.editable, m.edit, m.ok, m.signals, m.stations);
      editor.setLots(m.lots, m.publicForms);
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
      showClock();
      setStat("congestion", "–");
    }
    view.setParkRecords(m.parks);
    if (landLatest) landLatest.parks = m.parks;
    editor.setParks(m.parks);
    view.setNetwork(m.positions, m.streets, m.lines, m.heights, m.bridges, m.signals, m.stations, m.ground);
    editor.setNetwork(m.positions, m.streets, m.drawn, m.canUndo, m.editable, m.edit, m.ok, m.signals, m.stations);
    editor.setLots(m.lots, m.publicForms);
    setBusy(false);
    streetCount = m.streets.length;
    if (m.edit && m.ok !== false) autosaveSoon(AUTOSAVE_AFTER_EDIT_MS);
    // Running when the streets changed: re-plan the rest of today on them,
    // once the player pauses drawing.
    if (m.edit && playing && !fast()) replanSoon();
    return;
  }
  if (m.type === "stationSite") {
    editor.siteAnswer(m.key, m.site);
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
  if (m.type === "land") {
    // A park laid out or cleared.
    editor.setParks(m.parks, m.ok);
    editor.setLots(m.lots);
    if (pending) {
      // Tomorrow was already worked out without this park: work it out
      // again with it, as after a street edit.
      pending = undefined;
      drawLandSoon(m.parks);
      setBusy(false);
      ahead = true;
      send({ type: "traffic" });
      return;
    }
    drawLandSoon(m.parks, m.ok ? m.buildings : undefined);
    setBudget(m.budget);
    setBusy(false);
    if (m.ok) autosaveSoon(AUTOSAVE_AFTER_EDIT_MS);
    return;
  }
  if (m.type === "lot") {
    editor.showLot(m.outline);
    showLot($("lot-body"), m.report);
    document.body.classList.add("open-lot");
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

/** The day whose construction sites go up as the clock runs, as last given to `view.setBuildings`. */
let buildingsToday = -1;

function setBudget(b: { balance: number }) {
  const bal = b.balance;
  setStat("budget", `${bal < 0 ? "−" : "+"}${fmt.format(Math.abs(bal))}`, bal < 0 ? "down" : bal > 0 ? "up" : undefined);
}

function applyState(m: State) {
  setStat("day", String(m.day));
  const chip = limitChip(m.limits);
  setStat("limit", chip.text, chip.trend);
  $("limit-chip").title = chip.title;
  showLimits($("limits"), $("limit-note"), m.limits);
  today = { day: m.day, households: m.households, people: m.people, arrivals: m.arrivals };
  shownArrivals = -1;
  showClock();
  setStat("buildings", fmt.format(m.buildings.length / BUILDING_STRIDE));
  setBudget(m.budget);
  // On a running day, today's new buildings go up as the clock runs.
  buildingsToday = m.traffic ? m.day : -1;
  view.setBuildings(m.buildings, buildingsToday);
  view.setParks(m.parks);
  editor.setParks(m.parks);
  if (m.traffic) {
    volume = m.traffic.volume;
    const s = m.traffic.stats;
    setStat("congestion", `${s.congestion_index.toFixed(2)}×`, s.congestion_index > 1.5 ? "down" : undefined);
    // The day's numbers go in the city panel only, not up on the map;
    // any "overnight…" toast goes away.
    status.textContent = openedNote;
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
  if (openedNote) status.textContent = openedNote;
  openedNote = "";
  showClock();
  setBusy(false);
  if (headStart) {
    continueHeadStart(m.day, m.households);
    return;
  }
  autosaveSoon(AUTOSAVE_EVERY_MS);
  if (playing && fast()) growOnly();
  else if (playing && !haveDay) nextDay();
}

/**
 * The demo city starts this many days in, so there is a town to look at.
 * The days are grown in small steps on the worker (growth only, no
 * traffic) while a progress card shows how far it has got.
 */
const DEMO_START_DAY = 12;
const HEAD_START_STEP = 1;
/** Day the city is being grown to; 0 when not growing ahead. */
let headStart = 0;
const LOADING_NOTES = [
  [0, "Laying out streets…"],
  [1, "The first families move in…"],
  [4, "Shops open where people walk past…"],
  [6, "Offices and workshops follow the workers…"],
  [9, "Land values rise near the busy corners…"],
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
  autosaveSoon(0);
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
  if (t instanceof HTMLButtonElement || t instanceof HTMLInputElement || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement) return;
  if (!$("report").hidden) return;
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
$("close-lot").onclick = () => {
  document.body.classList.remove("open-lot");
  editor.showLot([]);
};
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
  remember("status", text);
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
/** Today's day number and who lives here by its end; `arrivals` (see the worker's state) says when they moved in. */
let today = { day: 0, households: 0, people: 0, arrivals: [] as number[] };
/** Move-ins already counted in the shown population; -1 to count again. */
let shownArrivals = -1;

/** Households and people moved in by the clock: today's later arrivals are not here yet. */
function showPopulation() {
  const a = today.arrivals;
  // With no day running (or waiting for the next), the city is shown as
  // it stands at the day's end.
  const t = haveDay ? clock : Infinity;
  let k = 0;
  while (k < a.length && a[k] <= t) k += 3;
  if (k === shownArrivals) return;
  shownArrivals = k;
  let households = today.households;
  let people = today.people;
  for (let i = k; i < a.length; i += 3) {
    households -= a[i + 1];
    people -= a[i + 2];
  }
  setStat("households", fmt.format(households));
  setStat("people", fmt.format(people));
}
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
  showPopulation();
  // Day and night follow the clock while a day runs; with no day to show
  // (drawing a new town, growth only) the town stands in daylight.
  view.setSkyTime(haveDay || waitingDay ? clock : NO_DAY_LIGHT);
}
/** The light shown when no day is running: late morning. */
const NO_DAY_LIGHT = 10.5 * 3600;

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

/**
 * Late night, when the streets are nearly empty, the clock runs twice as
 * fast: at 2× a day lasts about three and a half minutes, about half a
 * minute of it dark.
 */
function nightFactor(t: number) {
  const night = t < 5.5 * 3600 || t >= 22.5 * 3600;
  return night ? 2 : 1;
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
const SPEED_TIPS: Record<string, string> = { "120": "2 game minutes a second", "360": "6 game minutes a second", "1200": "20 game minutes a second" };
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
  ["Taxes", ["building_tax_rate", "land_tax_rate", "income_tax_rate"]],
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
  ["income_tax_rate", "Local income tax", 0, 0.08, 0.005, (v) => `${(v * 100).toFixed(1)}%`],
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
  input.onchange = () => {
    send({ type: "policy", name: key, value: Number(input.value) });
    autosaveSoon(AUTOSAVE_AFTER_EDIT_MS);
  };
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
/** Puts the viewer back to a city that has not started: paused at midnight, nothing on the streets. */
function resetView() {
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
  // A new city autosaves in a slot of its own.
  autosaveId = undefined;
  lastAutosave = 0;
}

function newCity(k: CityKind, grown = k === "demo") {
  kind = k;
  resetView();
  cityName = k === "blank" ? "New town" : townName(seed);
  showCityName();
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
  // Keep the city as it is now, so Continue picks up right here.
  autosave();
  showLandChips();
  showOverlay("start", true);
  void showSaves().then(() => ($("start-saves").hidden ? $("start-demo") : $("start-continue")).focus());
}
$("start-blank").onclick = () => {
  showOverlay("start", false);
  newCity("blank");
};
// One of the pre-grown showcase cities at random when the site has them,
// else a generated town on the chosen land.
$("start-demo").onclick = () => {
  if (showcases.length) {
    void openShowcase(showcases[Math.floor(Math.random() * showcases.length)]);
    return;
  }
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
// ---------- Saved cities ----------
// The whole simulation saves to a file (crates/sim/src/save.rs). Saves are
// kept in this browser, can be downloaded to move a city to another
// device, and the running city autosaves: each city in a slot of its own,
// the newest few kept.

/** Autosave at most this often while the days go by. */
const AUTOSAVE_EVERY_MS = 60_000;
/** After an edit or a policy change, autosave this soon. */
const AUTOSAVE_AFTER_EDIT_MS = 4_000;
const TOWN_NAMES = [
  "Ashford", "Brookmere", "Calder", "Dunmore", "Elmstead", "Fairhaven", "Glenrock", "Harrowgate",
  "Ivybridge", "Kestrel Bay", "Longford", "Millbrook", "Northam", "Oakhurst", "Pennick", "Queensferry",
  "Redwater", "Saltmarsh", "Thornbury", "Upton Vale", "Westcliff", "Yarrow",
];
const townName = (s: number) => TOWN_NAMES[Math.abs(s) % TOWN_NAMES.length];

let cityName = "New town";
/** The slot this city autosaves to, made at its first autosave. */
let autosaveId: string | undefined;
let lastAutosave = 0;
let autosaveTimer = 0;
let autosaveInFlight = false;
/** Street records in the current network, so an empty map is not autosaved. */
let streetCount = 0;
/** A save file is being opened. */
let loadingFile = false;
const saveName = $<HTMLInputElement>("save-name");
const saveList = $<HTMLUListElement>("save-list");
const startSaveList = $<HTMLUListElement>("start-save-list");
const fileInput = $<HTMLInputElement>("save-file");

function showCityName() {
  saveName.value = cityName;
}
saveName.onchange = () => {
  cityName = saveName.value.trim() || cityName;
  showCityName();
};

/** Whether the city has anything worth keeping, and nothing covers it. */
function canAutosave() {
  return $("start").hidden && $("loading").hidden && !headStart && !loadingFile && (streetCount > 0 || today.day > 0);
}

/** When the autosave timer goes off, ms since 1970. */
let autosaveDue = 0;

/**
 * Autosave `ms` from now. With `ms` of [AUTOSAVE_EVERY_MS] (a day went by)
 * that is a minute after the last autosave instead, so a fast clock does
 * not save every day. An autosave already due sooner stands.
 */
function autosaveSoon(ms: number) {
  if (!canAutosave()) return;
  const at = ms >= AUTOSAVE_EVERY_MS ? lastAutosave + ms : Date.now() + ms;
  if (autosaveTimer && autosaveDue <= at) return;
  clearTimeout(autosaveTimer);
  autosaveDue = at;
  autosaveTimer = window.setTimeout(autosave, Math.max(0, at - Date.now()));
}

function autosave() {
  clearTimeout(autosaveTimer);
  autosaveTimer = 0;
  if (!canAutosave() || autosaveInFlight) return;
  autosaveInFlight = true;
  lastAutosave = Date.now();
  autosaveId ??= newSaveId(true);
  requestSave(autosaveId);
}

/** What the viewer knows about the city, for a save's summary. */
function viewSummary(): Omit<SaveSummary, "day" | "people" | "households" | "buildings"> {
  // Tomorrow already worked out (or on its way) is what the worker saves:
  // that city resumes at its midnight.
  const tomorrow = ahead || pending !== undefined;
  return {
    name: cityName,
    savedAt: Date.now(),
    clock: tomorrow ? 0 : Math.floor(clock),
    traffic: haveDay || waitingDay || tomorrow,
    landform: Number(landSelect.value),
    kind,
    seed,
  };
}

function requestSave(key: string) {
  send({ type: "save", key, summary: viewSummary() });
}

/** A save came back from the worker: keep it or hand it over. */
async function stored(key: string, summary: SaveSummary, bytes: Uint8Array) {
  if (key === "report") {
    void reportSaved(summary, bytes);
    return;
  }
  if (key === "download") {
    download(bytes, summary);
    status.textContent = `Downloaded “${summary.name}”. Open it here or on another device with Open file.`;
    return;
  }
  const auto = isAutosave(key);
  try {
    await putSave(key, summary, bytes);
    if (auto) {
      autosaveInFlight = false;
      $("autosave-note").textContent = `Autosaved at day ${summary.day}, ${clockText(summary.clock)}.`;
    } else {
      status.textContent = `Saved “${summary.name}” (day ${summary.day}, ${fmt.format(summary.people)} people).`;
    }
  } catch (err) {
    autosaveInFlight = false;
    status.textContent = `Could not save in this browser (${String(err)}). Download the city to keep it.`;
  }
  void showSaves();
}

function download(bytes: Uint8Array, summary: SaveSummary) {
  downloadBlob(new Blob([bytes as BlobPart], { type: "application/octet-stream" }), fileName(summary));
}

function downloadBlob(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

const clockText = (t: number) => `${String(Math.floor(t / 3600)).padStart(2, "0")}:${String(Math.floor((t % 3600) / 60)).padStart(2, "0")}`;

function describe(s: SaveSummary) {
  return `Day ${s.day} · ${fmt.format(s.people)} people · ${ago(s.savedAt)}`;
}

/** Opens a save file's bytes as the city. */
function openBytes(bytes: Uint8Array, from?: SaveEntry) {
  // The open city stops; anything it still has under way finishes first.
  setPlaying(false);
  clearTimeout(autosaveTimer);
  autosaveTimer = 0;
  loadingFile = true;
  frameOpened = true;
  loadedFrom = from;
  status.textContent = "Opening the city…";
  setBusy(true);
  send({ type: "load", bytes });
}
/** The stored save being opened, if it came from this browser. */
let loadedFrom: SaveEntry | undefined;
/** Shown once the opened city's first state arrives (which clears the status). */
let openedNote = "";

/** The worker read a save: the viewer starts over on the loaded city. */
function cityLoaded(summary: SaveSummary) {
  resetView();
  loadingFile = false;
  headStart = 0;
  kind = summary.kind ?? "blank";
  seed = summary.seed ?? seed;
  if (summary.landform !== undefined) landSelect.value = String(summary.landform);
  cityName = summary.name || "Saved town";
  showCityName();
  // An autosave carries on in its own slot; a named save stays as saved
  // until saved again.
  autosaveId = loadedFrom && isAutosave(loadedFrom.id) ? loadedFrom.id : undefined;
  lastAutosave = Date.now();
  clock = summary.traffic ? summary.clock ?? 0 : 0;
  showClock();
  showOverlay("start", false);
  showOverlay("loading", false);
  openedNote =
    summary.day === 0 && !summary.people
      ? `Opened “${cityName}”. Press Run to watch people move in.`
      : `Opened “${cityName}”, day ${summary.day}. Press Run to carry on.`;
  // Today's trips are planned again before the day shows.
  status.textContent = summary.traffic ? `Opened “${cityName}”. Planning the day’s trips…` : openedNote;
  if (playOnLoad) {
    playOnLoad = false;
    openedNote = `${cityName}, day ${summary.day}: ${fmt.format(summary.people ?? 0)} people. Working out today's traffic…`;
    status.textContent = openedNote;
    setPlaying(true);
  }
}

async function openStored(entry: SaveEntry) {
  const bytes = await readSave(entry.id);
  if (!bytes) {
    status.textContent = `“${entry.name}” is no longer saved in this browser.`;
    void showSaves();
    return;
  }
  openBytes(bytes, entry);
}

/** One row of a list of saves: open it, download it, or (twice) delete it. */
function saveRow(entry: SaveEntry, compact = false): HTMLLIElement {
  const li = document.createElement("li");
  const open = document.createElement("button");
  open.className = "save-open";
  open.innerHTML = `<b></b><span></span>`;
  open.querySelector("b")!.textContent = isAutosave(entry.id) ? `${entry.name} (autosave)` : entry.name;
  open.querySelector("span")!.textContent = describe(entry);
  open.title = `Open “${entry.name}”`;
  open.onclick = () => void openStored(entry);
  li.appendChild(open);
  if (compact) return li;
  const down = document.createElement("button");
  down.className = "save-icon";
  down.innerHTML = icon("download");
  down.setAttribute("aria-label", `Download “${entry.name}”`);
  down.title = "Download as a file";
  down.onclick = async () => {
    const bytes = await readSave(entry.id);
    if (bytes) download(bytes, entry);
  };
  const del = document.createElement("button");
  del.className = "save-icon danger";
  del.innerHTML = icon("close");
  del.setAttribute("aria-label", `Delete “${entry.name}”`);
  del.title = "Delete (press twice)";
  let armed = 0;
  del.onclick = async () => {
    if (!armed) {
      del.classList.add("armed");
      del.title = "Press again to delete";
      armed = window.setTimeout(() => {
        armed = 0;
        del.classList.remove("armed");
        del.title = "Delete (press twice)";
      }, 3000);
      return;
    }
    clearTimeout(armed);
    if (entry.id === autosaveId) autosaveId = undefined;
    await deleteSave(entry.id);
    void showSaves();
  };
  li.append(down, del);
  return li;
}

/** Refreshes the lists of saves in the city panel and the start menu. */
async function showSaves() {
  let saves: SaveEntry[] = [];
  try {
    saves = await listSaves();
  } catch {
    // No IndexedDB (private browsing in some browsers): files still work.
    $("autosave-note").textContent = "This browser cannot keep saves here; download the city to keep it.";
  }
  saveList.replaceChildren(...saves.map((e) => saveRow(e)));
  if (!saves.length) {
    const li = document.createElement("li");
    li.className = "empty";
    li.textContent = "No saved cities yet. The city autosaves as it runs.";
    saveList.appendChild(li);
  }
  const [newest, ...rest] = saves;
  $("start-saves").hidden = !newest;
  $("start-demo").classList.toggle("featured", !newest);
  if (newest) {
    $("start-continue-note").textContent = `${newest.name}: ${describe(newest)}`;
    $("start-continue").onclick = () => void openStored(newest);
  }
  startSaveList.replaceChildren(...rest.slice(0, 4).map((e) => saveRow(e, true)));
}

$("save-now").onclick = () => {
  cityName = saveName.value.trim() || cityName;
  showCityName();
  // The same name saves over the earlier save of that name.
  void listSaves()
    .catch(() => [] as SaveEntry[])
    .then((saves) => {
      const same = saves.find((e) => !isAutosave(e.id) && e.name === cityName);
      status.textContent = `Saving “${cityName}”…`;
      requestSave(same?.id ?? newSaveId());
    });
};
$("save-download").onclick = () => {
  cityName = saveName.value.trim() || cityName;
  requestSave("download");
};
$("save-layout").onclick = () => {
  cityName = saveName.value.trim() || cityName;
  send({ type: "layout", name: cityName });
};
const pickFile = () => fileInput.click();
$("save-open").onclick = pickFile;
$("start-open").onclick = pickFile;
fileInput.onchange = async () => {
  const file = fileInput.files?.[0];
  fileInput.value = "";
  if (file) openBytes(new Uint8Array(await file.arrayBuffer()));
};
// Leaving the page (or hiding it on a phone): save what is there now.
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") autosave();
});
void showSaves();
// The "ago" times in the lists stay current.
setInterval(() => void showSaves(), 60_000);

// ---------- Report an issue ----------
// One file with everything needed to see what the player saw (report.ts):
// taken the moment the dialog opens, with the clock paused, so the save,
// the picture and the view all agree. The note is added on sending.

/** The report under way, without its note; its save is still on the way while undefined. */
let draft: Omit<Report, "note" | "save" | "city"> | undefined;
let draftSave: { city: SaveSummary; save: string } | undefined;
let resumeAfterReport = false;
const reportState = $("report-state");
const shareReport = $<HTMLButtonElement>("report-share");
const downloadReport = $<HTMLButtonElement>("report-download");

function viewState(): ViewState {
  const panels = (["hud", "side", "lot"] as const).filter((p) => document.body.classList.contains(`open-${p}`));
  return {
    camera: view.cameraState(),
    clock: Math.floor(clock),
    day: today.day,
    playing,
    speed: speed.value,
    tool: editor.toolState(),
    layers: { traffic: layers.traffic, lines: layers.lines },
    panels,
    traffic: haveDay,
    savedAhead: ahead || pending !== undefined,
    status: status.textContent ?? "",
  };
}

function openReport() {
  if (!$("report").hidden) return;
  resumeAfterReport = playing;
  if (playing) setPlaying(false);
  cityName = saveName.value.trim() || cityName;
  const shot = view.snapshot();
  draft = {
    liveCityReport: REPORT_VERSION,
    createdAt: new Date().toISOString(),
    build: { commit: typeof __COMMIT__ === "string" ? __COMMIT__ : "dev" },
    device: {
      userAgent: navigator.userAgent,
      viewport: [window.innerWidth, window.innerHeight],
      pixelRatio: window.devicePixelRatio,
      touch: matchMedia("(pointer: coarse)").matches,
    },
    view: viewState(),
    log: recentLog(),
    screenshot: shot,
  };
  draftSave = undefined;
  $<HTMLImageElement>("report-shot").src = shot;
  shareReport.hidden = !canShareFiles();
  shareReport.disabled = downloadReport.disabled = true;
  reportState.textContent = "Packing the city…";
  $("report").hidden = false;
  document.body.classList.add("report-open");
  requestSave("report");
  // On a phone the keyboard would cover the picture: focus only with a mouse.
  if (!small.matches) $("report-note").focus();
}

async function reportSaved(city: SaveSummary, bytes: Uint8Array) {
  if (!draft) return;
  const save = await toBase64(bytes);
  if (!draft) return;
  draftSave = { city, save };
  shareReport.disabled = downloadReport.disabled = false;
  const mb = (save.length + draft.screenshot.length) / 1e6;
  reportState.textContent = `Ready: day ${city.day}, ${fmt.format(city.people)} people, ${mb.toFixed(1)} MB.`;
}

function closeReport() {
  $("report").hidden = true;
  document.body.classList.remove("report-open");
  draft = draftSave = undefined;
  $<HTMLTextAreaElement>("report-note").value = "";
  if (resumeAfterReport) setPlaying(true);
  resumeAfterReport = false;
}

function finishedReport(): Report | undefined {
  if (!draft || !draftSave) return undefined;
  const note = $<HTMLTextAreaElement>("report-note").value.trim();
  // Readable fields first, the big picture and save last.
  const d = draft;
  return {
    liveCityReport: d.liveCityReport,
    createdAt: d.createdAt,
    note,
    build: d.build,
    device: d.device,
    city: draftSave.city,
    view: d.view,
    log: d.log,
    screenshot: d.screenshot,
    save: draftSave.save,
  };
}

$("open-report").onclick = openReport;
$("report-cancel").onclick = closeReport;
downloadReport.onclick = () => {
  const r = finishedReport();
  if (!r) return;
  // The picture comes along in the report itself; one file is enough here.
  const [file] = reportFiles(r);
  downloadBlob(file, file.name);
  closeReport();
  status.textContent = `Downloaded “${file.name}”. Attach it in your chat with Claude.`;
};
shareReport.onclick = () => {
  const r = finishedReport();
  if (!r) return;
  // Built and handed over at once: the share sheet only opens straight
  // after a tap. The picture goes along on its own too, to show in a chat.
  const files = reportFiles(r);
  const both = navigator.canShare?.({ files }) ? files : files.slice(0, 1);
  navigator
    .share({ files: both, title: both[0].name, text: r.note || undefined })
    .then(() => {
      closeReport();
      status.textContent = "Report shared.";
    })
    .catch((err: unknown) => {
      if ((err as Error)?.name === "AbortError") return;
      reportState.textContent = `Could not share (${String(err)}). Download it instead.`;
    });
};
window.addEventListener(
  "keydown",
  (e) => {
    if ($("report").hidden || e.key !== "Escape") return;
    e.stopImmediatePropagation();
    closeReport();
  },
  true,
);

/** A bug report being opened: its view is restored once the city is in. */
let reportView: ViewState | undefined;

/**
 * Opens a report (its JSON text) as the player saw it: the city from its
 * save, the camera, layers and time of day. For `open-report.mjs`.
 */
async function openReportFile(text: string) {
  const r = parseReport(text);
  reportView = r.view;
  layers.traffic = r.view.layers.traffic;
  layers.lines = r.view.layers.lines;
  applyLayers();
  showOverlay("start", false);
  openBytes(await fromBase64(r.save));
}

/** What the viewer is doing, for scripts that wait for it (open-report.mjs). */
function progress() {
  return { busy, loading: loadingFile, edits: edits.length, day: today.day, haveDay, waitingDay, moversPending, clock };
}

// ---------- Showcase cities ----------
// Cities laid out to show what the simulation grows, opened already grown
// from save files the site builds (crates/sim/src/showcase.rs). Without
// them (a local build that skipped them) the list stays hidden.
const LAND_LABELS: Record<string, string> = {
  Flat: "Flat land", Hills: "Rolling hills", RiverValley: "River valley", Lakes: "Lakes",
  Highlands: "Highlands", Coast: "Coast",
};
type Showcase = { id: string; name: string; blurb: string; land: string; days: number; file: string };
/** Run the opened city at once: a showcase is there to be watched. */
let playOnLoad = false;
/** Turn the view to the opened city when its streets arrive. */
let frameOpened = false;
/** The site's showcase cities, empty until (or unless) the index loads. */
let showcases: Showcase[] = [];
async function showShowcases() {
  let list: Showcase[] = [];
  try {
    const r = await fetch("./showcase/index.json");
    if (r.ok) list = (await r.json()) as Showcase[];
  } catch {
    return;
  }
  const rows = list.map((c) => {
    const li = document.createElement("li");
    const open = document.createElement("button");
    open.className = "save-open";
    open.innerHTML = `<b></b><span></span>`;
    open.querySelector("b")!.textContent = c.name;
    open.querySelector("span")!.textContent = `${LAND_LABELS[c.land] ?? c.land} · day ${c.days} · ${c.blurb}`;
    open.title = `Open ${c.name}`;
    open.onclick = () => void openShowcase(c);
    li.appendChild(open);
    return li;
  });
  $("showcase-list").replaceChildren(...rows);
  $("start-showcase").hidden = rows.length === 0;
  showcases = list;
  if (list.length) {
    $("start-demo-title").textContent = "Showcase city";
    $("start-demo-note").textContent =
      `One of ${list.length} cities already grown for months, picked at random: transit, traffic and tens of thousands of people.`;
  }
}
async function openShowcase(c: Showcase) {
  showOverlay("start", false);
  status.textContent = `Fetching ${c.name}…`;
  setBusy(true);
  try {
    const r = await fetch(`./showcase/${c.file}`);
    if (!r.ok) throw new Error(`${r.status}`);
    const bytes = new Uint8Array(await r.arrayBuffer());
    setBusy(false);
    playOnLoad = true;
    openBytes(bytes);
  } catch (e) {
    setBusy(false);
    status.textContent = `Could not fetch ${c.name} (${String(e)}).`;
  }
}
void showShowcases();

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
  /** A stroke of the park brush through `points` (x, y, x, y, ...), as a drag paints it. */
  parkStroke: (points: number[], on = true) => send({ type: "parkStroke", points, on }),
  editor,
  at: (hours: number) => {
    clock = hours * 3600;
    showClock();
    requestMovers();
  },
  view,
  /** Opens a bug report file's text as the player saw it. */
  openReport: (text: string) => openReportFile(text),
  /** What the viewer is doing, for scripts that wait before a screenshot. */
  progress,
};
