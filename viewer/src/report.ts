// Bug reports: one file holding everything needed to see what the player
// saw. The city's own save, where the camera was, the time of day, the
// chosen tool and layers, what the viewer said lately, a picture of the
// map, and the player's note. `viewer/scripts/open-report.mjs` unpacks a
// report and opens it headless at the same view; `window.liveCity
// .openReport` opens one in the viewer.
//
// The file is JSON with the small readable fields first and the two big
// ones (the picture, then the save) last, so its head can be read on its own.

import type { SaveSummary } from "./saves";

/** Bumped when a field is renamed or changes meaning. */
export const REPORT_VERSION = 1;

export interface CameraState {
  /** Three.js scene coordinates (x east, y up, z south; the world centre at 0). */
  position: [number, number, number];
  target: [number, number, number];
  fov: number;
  /** The ground point looked at, in simulation metres (x east, y north). */
  lookingAt: [number, number];
  /** Camera distance from the point looked at, metres. */
  distance: number;
}

export interface ToolState {
  /** look, inspect, road, bulldoze, signal or line. */
  tool: string;
  /** Road kind for the road tool (0 car-free, 1 local, 2 avenue, 3 expressway, 5 alley). */
  kind?: number;
  /** Road shape for the road tool. */
  shape?: string;
  /** Vehicle for the line tool (0 bus, 1 tram, 2 metro). */
  vehicle?: number;
  /** Points or stops placed so far for a road or line being drawn. */
  placed: number;
}

export interface ViewState {
  camera: CameraState;
  /** Time of day shown, seconds since midnight. */
  clock: number;
  day: number;
  /** The clock was running when the report was started. */
  playing: boolean;
  /** Game minutes per real second, or "fast" (growth only). */
  speed: string;
  tool: ToolState;
  layers: { traffic: boolean; lines: boolean };
  /** Drawers and the lot inspector that were open. */
  panels: string[];
  /** Today's traffic was showing (not just grown days). */
  traffic: boolean;
  /**
   * Tomorrow was already worked out when the report was made, so the save
   * holds the city at the coming midnight, not at `clock`.
   */
  savedAhead: boolean;
  status: string;
}

export interface LogEntry {
  /** Milliseconds since the page opened. */
  t: number;
  kind: "status" | "error";
  text: string;
}

export interface Report {
  liveCityReport: number;
  /** Wall-clock time of the report, ISO 8601. */
  createdAt: string;
  note: string;
  build: { commit: string };
  device: {
    userAgent: string;
    /** CSS pixels. */
    viewport: [number, number];
    pixelRatio: number;
    touch: boolean;
  };
  city: SaveSummary;
  view: ViewState;
  log: LogEntry[];
  /** The map as drawn (no HUD), a JPEG data URL. */
  screenshot: string;
  /** The city's save file (crates/sim/src/save.rs), base64. */
  save: string;
}

// ---------- What the viewer said lately ----------

const LOG_KEPT = 40;
const log: LogEntry[] = [];
const started = performance.now();

/** Keeps a status message or an error for the next report. */
export function remember(kind: LogEntry["kind"], text: string) {
  if (!text || log[log.length - 1]?.text === text) return;
  log.push({ t: Math.round(performance.now() - started), kind, text });
  if (log.length > LOG_KEPT) log.shift();
}

window.addEventListener("error", (e) => remember("error", `${e.message} (${e.filename}:${e.lineno})`));
window.addEventListener("unhandledrejection", (e) => remember("error", `Unhandled: ${String(e.reason)}`));

export const recentLog = () => log.slice();

// ---------- Packing and unpacking ----------

/** Base64 of `bytes`, without stalling the page on a big city. */
export function toBase64(bytes: Uint8Array): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).slice(String(r.result).indexOf(",") + 1));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(new Blob([bytes as BlobPart]));
  });
}

export async function fromBase64(b64: string): Promise<Uint8Array> {
  const r = await fetch(`data:application/octet-stream;base64,${b64}`);
  return new Uint8Array(await r.arrayBuffer());
}

/** Reads a report file's text; throws if it is not one. */
export function parseReport(text: string): Report {
  const r = JSON.parse(text) as Report;
  if (typeof r?.liveCityReport !== "number" || typeof r.save !== "string") throw new Error("not a Live City report");
  return r;
}

/** "Live City report - Riverside day 63 0815.json". */
export function reportFileName(r: Pick<Report, "city" | "view">): string {
  const safe = r.city.name.replace(/[\\/:*?"<>|]+/g, " ").trim() || "City";
  const t = Math.floor(r.view.clock);
  const hhmm = `${String(Math.floor(t / 3600)).padStart(2, "0")}${String(Math.floor((t % 3600) / 60)).padStart(2, "0")}`;
  return `Live City report - ${safe} day ${r.view.day} ${hhmm}.json`;
}

/** The report as files to share or download: the report, and its picture on its own to show in a chat. */
export function reportFiles(r: Report): File[] {
  const name = reportFileName(r);
  const files = [new File([JSON.stringify(r)], name, { type: "application/json" })];
  const comma = r.screenshot.indexOf(",");
  if (comma > 0) {
    const bin = atob(r.screenshot.slice(comma + 1));
    const jpeg = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) jpeg[i] = bin.charCodeAt(i);
    files.push(new File([jpeg], name.replace(/\.json$/, ".jpg"), { type: "image/jpeg" }));
  }
  return files;
}

/** Whether this browser can hand files to the system share sheet (iPhone, iPad, Mac Safari, Android). */
export function canShareFiles(): boolean {
  try {
    const probe = new File(["{}"], "probe.json", { type: "application/json" });
    return typeof navigator.share === "function" && !!navigator.canShare?.({ files: [probe] });
  } catch {
    return false;
  }
}
