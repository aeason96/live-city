# Viewer

Browser 3D viewer (TypeScript + Three.js) over the Rust core compiled to
WebAssembly. See `docs/design.md`, milestone 4.

Playable online at https://aeason96.github.io/live-city/ . The `Pages`
workflow (`.github/workflows/pages.yml`) rebuilds and redeploys it on every
push to `main`.

## WebAssembly bindings

`crates/wasm` exposes a `Sim` class: a sandbox town that the viewer can grow
day by day, drive traffic through, read (node positions, streets, buildings,
transit lines, link volumes, budget) and steer with policy levers. Bulk data
comes back as flat typed arrays; see the doc comments in
`crates/wasm/src/lib.rs` for each record layout.

Needs the `wasm32-unknown-unknown` target (installed by `rust-toolchain.toml`)
and `wasm-bindgen-cli` 0.2.100 (`cargo install wasm-bindgen-cli --version 0.2.100`).

```sh
viewer/scripts/build-wasm.sh          # browser build -> viewer/pkg
viewer/scripts/build-wasm.sh nodejs   # Node build    -> viewer/pkg-node
node viewer/test/smoke.mjs            # grows a town and drives a day under Node
```

## Running the viewer

```sh
cd viewer
npm install
npm run wasm      # build the simulation for the browser
npm run dev       # open the printed localhost URL
```

The **start menu** on launch picks the land (flat, rolling hills, a river
valley, lakes, highlands or a coast) and how to begin: a **blank map**, or
a **demo city** already grown to day 50 (a progress card shows the days
being grown, which takes a few seconds). **Start menu** in the city panel
brings it back. In the city panel, **New land** makes new land of the same
kind and **Demo town** lays out a new town fitted to that land each time
it is pressed. `?demo` opens a generated town on day 0, `?demo=classic`
the old flat grid town, `?blank` a blank map (all three skip the menu),
and `?land=N` picks the land (0 flat to 5 coast).

**Saving.** The city autosaves as it runs (a minute after the last
autosave when a new day starts, a few seconds after an edit or a policy
change, and when the tab is hidden), each city in a slot of its own,
the newest three kept. **Saved cities** in the city panel saves under a
name (the same name saves over the earlier save), **Download** saves a
`.livecity` file and **Open file** opens one, to move a city between
devices. The start menu offers **Continue** with the newest save and
lists a few others. Saves live in the browser's IndexedDB
(`src/saves.ts`); the bytes are the simulation's own save format
(`crates/sim/src/save.rs`), with a JSON summary (name, day, people,
clock) stored readable inside each file. A loaded city resumes at the
saved time of day; saves keep no trips, so that day's trips are planned
again on opening (a few seconds, "Planning the day's trips…"). **Download layout**
saves just what was laid out (land, streets, stations, lines, lights,
policies) as readable JSON (`docs/layouts/README.md`); **Open file**
builds a layout file into a town on day 0.

**Reporting an issue.** **Report** in the top bar pauses the city, takes a
picture of the map and saves the city, then asks for an optional note.
**Share** (phones, tablets and Safari) sends one report file plus the
picture through the share sheet, for example to the Claude app;
**Download** saves the report file to attach in a chat. The file is JSON
(`src/report.ts`): note, save, camera, time of day, tool, layers, device,
build commit, recent messages, picture. `node scripts/open-report.mjs
<report> [out-dir]` unpacks one and reopens it headless at the same view
(`replayed.png`, beside the player's `reported.jpg`).

**Drawing roads** on a blank map: pick a street kind, then a shape
(keys 1 to 4): **Straight** streets one after another; **Curve** (start,
bend point, end; the next curve carries on smoothly from the last);
**Freeform** (click points, then Enter, Build road or click the last
point again); **Circle** (centre, then radius). Straight streets are drawn
click to click; for the other shapes dragging works too: drag out a
circle from its centre, or paint a freeform road. A ghost of the road follows the cursor, and
the ring under it shows what the click snaps to: green joins a junction
or street, blue sits on a 15° angle guide (drawn as a line), white is
free or on the grid. A road that can't be built turns red and the hint
says why. Backspace or Ctrl+Z takes back the last point. Edits made
while the simulation is busy wait their turn (shown as grey ghosts and
"building…") instead of being dropped.

Move the map with WASD or the arrow keys, or drag (right-drag while a build tool is active). Q/E or middle-drag turn it; scroll or R/F zoom. **Grow** advances one
day at a time (developers build, people move in). **Run a traffic day** plans
everyone's trips and drives them; streets are then coloured by car volume
(grey = unused, green to red = busiest). Add `?seed=N` to the URL for a
different town. The simulation runs in a Web Worker.

## Model gallery

`gallery.html` shows every model the viewer draws (each building form and
architectural style from `styles.ts`,
construction stages, vehicles, people) and every colour list they pick from,
built by the same code as the city view, so a change to `buildings.ts` or
`vehicles.ts` shows in both. Each model has a short id (H3, O2, V1...) to
name it in change requests, and `gallery.html#h3` opens one directly. Online
at https://aeason96.github.io/live-city/gallery.html .

```sh
npm run dev           # then open /gallery.html
npm run gallery       # standalone build into dist-gallery/, no WebAssembly needed
```
