// Saved cities in the browser: an autosave and any number of named saves,
// kept in IndexedDB (a demo town is a few megabytes, too big for
// localStorage). The bytes are the simulation's own save format
// (crates/sim/src/save.rs); the summary shown in lists is stored beside
// them, so listing never reads the cities themselves.

/** What a list of saves shows, also stored readable inside each save file. */
export interface SaveSummary {
  name: string;
  /** Wall-clock time of the save, ms since 1970. */
  savedAt: number;
  day: number;
  people: number;
  households: number;
  buildings: number;
  /** Time of day the viewer was showing, seconds since midnight. */
  clock: number;
  /** The viewer was showing the day's traffic (not just grown days). */
  traffic: boolean;
  /** Land the city stands on, as the land picker numbers it. */
  landform: number;
  kind: "blank" | "demo" | "classic";
  seed: number;
}

export interface SaveEntry extends SaveSummary {
  /** "auto-…" for an autosave, "save-…" for a named save. */
  id: string;
  /** Bytes on disk. */
  size: number;
}

/** Autosaves kept: one per city, for the most recent cities. */
export const AUTOSAVES_KEPT = 3;

export const isAutosave = (id: string) => id.startsWith("auto-");

const DB = "live-city";
const SUMMARIES = "summaries";
const FILES = "files";

let opened: Promise<IDBDatabase> | undefined;

function db(): Promise<IDBDatabase> {
  opened ??= new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () => {
      req.result.createObjectStore(SUMMARIES, { keyPath: "id" });
      req.result.createObjectStore(FILES);
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => {
      opened = undefined;
      reject(req.error);
    };
  });
  return opened;
}

function done<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

function finished(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
    tx.onabort = () => reject(tx.error ?? new Error("save aborted"));
  });
}

/** Every save, newest first. */
export async function listSaves(): Promise<SaveEntry[]> {
  const tx = (await db()).transaction(SUMMARIES, "readonly");
  const all = await done(tx.objectStore(SUMMARIES).getAll() as IDBRequest<SaveEntry[]>);
  return all.sort((a, b) => b.savedAt - a.savedAt);
}

/**
 * Stores a save under `id`, replacing any save with that id. After an
 * autosave, autosaves beyond the newest few are dropped.
 */
export async function putSave(id: string, summary: SaveSummary, bytes: Uint8Array): Promise<void> {
  const tx = (await db()).transaction([SUMMARIES, FILES], "readwrite");
  tx.objectStore(SUMMARIES).put({ ...summary, id, size: bytes.length });
  tx.objectStore(FILES).put(bytes, id);
  await finished(tx);
  if (!isAutosave(id)) return;
  const old = (await listSaves()).filter((s) => isAutosave(s.id)).slice(AUTOSAVES_KEPT);
  for (const s of old) await deleteSave(s.id);
}

export async function readSave(id: string): Promise<Uint8Array | undefined> {
  const tx = (await db()).transaction(FILES, "readonly");
  return done(tx.objectStore(FILES).get(id) as IDBRequest<Uint8Array | undefined>);
}

export async function deleteSave(id: string): Promise<void> {
  const tx = (await db()).transaction([SUMMARIES, FILES], "readwrite");
  tx.objectStore(SUMMARIES).delete(id);
  tx.objectStore(FILES).delete(id);
  await finished(tx);
}

/** A fresh id for a named save or an autosave. */
export const newSaveId = (auto = false) => `${auto ? "auto" : "save"}-${Date.now().toString(36)}${Math.floor(Math.random() * 1296).toString(36)}`;

/** "5 min ago", "yesterday", or a date. */
export function ago(t: number, now = Date.now()): string {
  const s = Math.max(0, (now - t) / 1000);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 2 * 86400) return "yesterday";
  return new Date(t).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** A file name for downloading a save: "Riverside - day 63.livecity". */
export function fileName(s: SaveSummary): string {
  const safe = s.name.replace(/[\\/:*?"<>|]+/g, " ").trim() || "City";
  return `${safe} - day ${s.day}.livecity`;
}
