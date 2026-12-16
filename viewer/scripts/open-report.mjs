#!/usr/bin/env node
// Opens a bug report from the viewer's "Report" button (viewer/src/report.ts).
//
//   node viewer/scripts/open-report.mjs <report> [out-dir] [--no-shot]
//
// Unpacks into out-dir (default ./report):
//   report.md      the note, city, view, device, build and recent messages
//   city.livecity  the save, for `live-city play out-dir/city.livecity N`
//   reported.jpg   the map as the player saw it (no HUD)
//   replayed.png   the viewer reopened headless at the same camera, time of
//                  day, layers and window size (HUD included), unless --no-shot
//
// The replay needs a built viewer: viewer/scripts/build-wasm.sh web, then
// (cd viewer && npm ci && npm run build). It serves viewer/dist itself.

import { createServer } from "node:http";
import { mkdirSync, readFileSync, writeFileSync, existsSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const noShot = args.includes("--no-shot");
const [input, outArg] = args.filter((a) => !a.startsWith("--"));
if (!input) {
  console.error("usage: node viewer/scripts/open-report.mjs <report> [out-dir] [--no-shot]");
  process.exit(2);
}
const out = resolve(outArg ?? "report");
mkdirSync(out, { recursive: true });

const text = readFileSync(input, "utf8");
const report = JSON.parse(text);
if (typeof report.liveCityReport !== "number" || typeof report.save !== "string") {
  console.error(`${input} is not a Live City report`);
  process.exit(1);
}

// ---------- Unpack ----------
writeFileSync(join(out, "city.livecity"), Buffer.from(report.save, "base64"));
const shot = /^data:image\/\w+;base64,(.*)$/s.exec(report.screenshot ?? "");
if (shot) writeFileSync(join(out, "reported.jpg"), Buffer.from(shot[1], "base64"));

const hhmm = (t) => `${String(Math.floor(t / 3600)).padStart(2, "0")}:${String(Math.floor((t % 3600) / 60)).padStart(2, "0")}`;
const { city, view, device, build } = report;
const cam = view.camera;
const md = [
  `# Live City report: ${city.name}, day ${view.day} ${hhmm(view.clock)}`,
  "",
  `**Note:** ${report.note || "(none)"}`,
  "",
  `- Made ${report.createdAt} on viewer build \`${build.commit}\``,
  `- City: ${city.kind} town, seed ${city.seed}, land ${city.landform}; day ${city.day}, ${city.people} people, ${city.households} households, ${city.buildings} buildings`,
  `- Clock ${hhmm(view.clock)} (${view.playing ? "running" : "paused"}, speed ${view.speed}); today's traffic ${view.traffic ? "showing" : "not run"}` +
    (view.savedAhead ? "; the save holds the city at the coming midnight (tomorrow was already worked out)" : ""),
  `- Looking at (${cam.lookingAt.map((v) => v.toFixed(0)).join(", ")}) m from ${cam.distance.toFixed(0)} m away`,
  `- Tool: ${JSON.stringify(view.tool)}; layers: ${JSON.stringify(view.layers)}; open panels: ${view.panels.join(", ") || "none"}`,
  `- Device: ${device.viewport.join("×")} CSS px at ${device.pixelRatio}×, ${device.touch ? "touch" : "mouse"}; ${device.userAgent}`,
  `- Status shown: ${view.status || "(none)"}`,
  "",
  "## Recent messages",
  "",
  ...(report.log.length ? report.log.map((e) => `- ${(e.t / 1000).toFixed(1)} s ${e.kind === "error" ? "**error** " : ""}${e.text}`) : ["(none)"]),
  "",
].join("\n");
writeFileSync(join(out, "report.md"), md);
console.log(md);
console.log(`Unpacked into ${out}: report.md, city.livecity${shot ? ", reported.jpg" : ""}`);
if (noShot) process.exit(0);

// ---------- Replay in the viewer ----------
const here = dirname(fileURLToPath(import.meta.url));
const dist = resolve(here, "../dist");
if (!existsSync(join(dist, "index.html"))) {
  console.error(`No built viewer at ${dist}: run viewer/scripts/build-wasm.sh web && (cd viewer && npm ci && npm run build), or pass --no-shot`);
  process.exit(1);
}
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json", ".woff2": "font/woff2", ".woff": "font/woff", ".png": "image/png", ".livecity": "application/octet-stream" };
const server = createServer((req, res) => {
  const path = join(dist, decodeURIComponent(new URL(req.url, "http://x").pathname));
  const file = path.endsWith("/") ? join(path, "index.html") : path;
  if (!file.startsWith(dist) || !existsSync(file) || !statSync(file).isFile()) {
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" });
  res.end(readFileSync(file));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/?blank`;

const { chromium } = createRequire(import.meta.url)("playwright");
const browser = await chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"] });
try {
  const [w, h] = device.viewport;
  const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
  page.on("console", (m) => m.type() === "error" && console.error(`viewer: ${m.text()}`));
  page.on("pageerror", (e) => console.error(`viewer: ${e.message}`));
  await page.goto(url);
  await page.waitForFunction(() => window.liveCity?.progress && !window.liveCity.progress().busy, null, { timeout: 120_000 });
  // The panels the player had open, as on their screen.
  await page.evaluate((panels) => {
    for (const p of ["hud", "side"]) document.body.classList.toggle(`open-${p}`, panels.includes(p));
  }, view.panels);
  await page.evaluate((t) => window.liveCity.openReport(t), text);
  // Wait for the city, then (if the player was watching a day) its trips
  // planned again and the people on the streets at that time.
  await page.waitForFunction(
    ({ day, traffic }) => {
      const p = window.liveCity.progress();
      return !p.busy && !p.loading && p.day === day && (!traffic || (p.haveDay && !p.waitingDay && !p.moversPending));
    },
    { day: city.day, traffic: city.traffic },
    { timeout: 300_000, polling: 250 },
  );
  // Two quiet frames for the last movers to be drawn.
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await page.screenshot({ path: join(out, "replayed.png") });
  console.log(`Replayed into ${join(out, "replayed.png")} (${w}×${h})`);
} finally {
  await browser.close();
  server.close();
}
