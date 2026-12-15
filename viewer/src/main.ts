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

showTraffic.onchange = () => view.colorStreets(showTraffic.checked ? volume : undefined);

const seed = Number(new URLSearchParams(location.search).get("seed") ?? 7);
send({ type: "init", seed });
// Debug hook for automated screenshots: window.liveCity.grow(n).
(window as unknown as { liveCity: object }).liveCity = {
  grow: (days: number) => {
    setBusy(true);
    send({ type: "grow", days });
  },
  traffic: () => trafficBtn.click(),
  view,
};
