# Live City: instructions for agents

Live City is a realism-first 3D city simulation with **no zoning**: buildings
emerge from accessibility, land value, demand and policy. It is built almost
entirely by AI agents, so every change must be verifiable by tests and
scenario metrics, not by eye. Read `docs/design.md` before starting work.

## Layout

| Path | What it is |
| --- | --- |
| `crates/network` | Multimodal sparse graph (CSR), contraction hierarchies (`ch.rs`), terrain (`terrain.rs`: hills, lakes, rivers), seeded RNG, synthetic test cities. `dijkstra` is the reference oracle. |
| `crates/transit` | Lines, timetables, timetable router (RAPTOR / CSA). |
| `crates/agents` | Households, firms, activity chains, destination/time/mode choice. |
| `crates/movement` | Mesoscopic queue model: free-flow time, flow capacity, storage and spillback per link. |
| `crates/land` | Parcels, accessibility, land value, developer agents. |
| `crates/economy` | `Policies` (every player lever), unit `Costs`, daily budget. `City::apply_policies` copies levers into model inputs; set levers on `city.policies`, not on model params directly. |
| `crates/sim` | `City` state, trip planning, the growth-limit readout (`limits.rs`), `run_traffic_day` with day-to-day learning (successive averages), save files (`save.rs`), readable layout files (`layout.rs`, examples in `docs/layouts/`), scenario harness (`scenario.rs`). |
| `crates/wasm` | WebAssembly bindings (`Sim`) the viewer drives: flat typed arrays out, policy levers in. No rules here. |
| `crates/runner` | Headless CLI binary `live-city` (list / run / run-all). |
| `viewer/` | Browser viewer (TypeScript + Three.js via WASM). Milestone 4. |

Dependency direction: `network` <- domain crates <- `sim` <- `runner`/viewer.
Domain crates must not depend on `sim`. Rendering code never contains rules.

## Commands

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p lc-runner -- run-all          # all scenarios
cargo run -p lc-runner -- run <scenario>   # one scenario, metrics as JSON
cargo run --release -p lc-runner -- bands <scenario>   # record a growth scenario's new bands (see Rules)
cargo run --release -p lc-runner -- new-demo town.livecity 2 7 50   # save a demo town (land, seed, days)
cargo run --release -p lc-runner -- play town.livecity 5 out.livecity # run any save (also the viewer's downloads) headless
cargo run --release -p lc-runner -- layout docs/layouts/hills-grid-tram.json 10   # build a readable layout file, run 10 days
cargo run --release -p lc-runner -- export-layout town.livecity town.json          # a save's layout as readable JSON
cargo run --release -p lc-runner -- bench-routing   # routing benchmark, 100k-node grid
cargo run --release -p lc-runner -- bench-day 43000 60   # ~100k people, fail if a day > 60 s
viewer/scripts/build-wasm.sh nodejs && node viewer/test/smoke.mjs   # wasm build under Node
node viewer/test/daylight.mjs   # day/night lighting (sun path, city lights)
node viewer/test/placement.mjs  # placement previews (lot under the cursor, station ground)
node viewer/test/parks.mjs      # a park's pond and clearing stay inside the park
node viewer/test/limits.mjs     # the limit readout names what holds the town back
node viewer/scripts/open-report.mjs report.json out/   # open a bug report (see below)
```

All of these must pass before you open a PR. CI runs the same.

## Bug reports from the viewer

The viewer's **Report** button (top bar, desktop and phone) packs one JSON
file (`viewer/src/report.ts`): the player's note, the city's save, the
camera, time of day, chosen tool, layers, open panels, window size, build
commit, recent status messages and errors, and a JPEG of the map. On
phones it goes through the share sheet (with the picture as a second
file), on desktop it downloads. When the user sends one (a chat upload
may have no extension: a report starts with `{"liveCityReport"`), open it
before anything else:

```sh
viewer/scripts/build-wasm.sh web && (cd viewer && npm ci && npm run build)   # once
node viewer/scripts/open-report.mjs <report> /tmp/report
cat /tmp/report/report.md            # note, city, view, device, recent messages
# /tmp/report/reported.jpg  what the player saw (map only)
# /tmp/report/replayed.png  the viewer reopened headless at the same view, HUD included
cargo run --release -p lc-runner -- play /tmp/report/city.livecity 3   # carry the city on headless
```

`--no-shot` only unpacks (no browser needed). In a page,
`window.liveCity.openReport(text)` opens a report's city at its view.
Reproduce the problem from the save, then fix it with a test or scenario
as usual.

## Rules

- **Determinism.** No wall-clock time, no unseeded randomness, no iteration
  over `HashMap` where order affects results. Use the city `seed`.
  Integer milliseconds for time. All randomness goes through
  `lc_network::rng::Rng`. Parallel code gives each item its own RNG
  stream (seed mixed with the item id) so results never depend on the
  number of threads.
- **Fixed tick.** Movement advances by `TICK_MS`. Planning happens per
  simulated day.
- **Data-oriented.** Flat `Vec`s / struct-of-arrays, indices not pointers.
  No per-agent heap allocation in hot loops.
- **Every fast algorithm has an oracle test.** E.g. contraction-hierarchy
  queries are compared with `lc_network::dijkstra` on random graphs.
- **Every behaviour change has a scenario.** Add it in
  `crates/sim/src/scenario.rs` with a check stating the realistic outcome
  (e.g. "frequent tram raises transit share on its corridor").
- **Growth scenarios run on several seeds and stay in band.** A scenario
  whose outcome hangs on chance (anything that grows a town) sets
  `seeds: GROWTH_SEEDS`: it runs on that many towns, its check reads each
  metric's mean, and each mean must stay in the band recorded in
  `crates/sim/src/scenario_bands.json`. Never re-seed a scenario or loosen
  a threshold to get green. If your change moves another scenario out of
  band, find out why; if it is a real effect of your change, record it
  with `live-city bands <scenario>` and list each moved metric (old band,
  new mean, why) in the PR.
- **No zoning concepts.** Never add residential/commercial/industrial zone
  types. Uses emerge from developer decisions.
- **Policies are parameters** read by existing model code, never scripted
  bonuses.
- **Saves keep loading.** Everything in `City` is saved (`crates/sim/src/save.rs`),
  by field name. A new field in any saved struct needs `#[serde(default)]`
  (or a default that keeps old saves meaningful) so older saves still load;
  a renamed field or enum variant, or a field whose meaning changed, bumps
  `SAVE_VERSION`. Caches that can be rebuilt are `#[serde(skip)]`.
- **Test maps are layout files.** To try a new map or scenario, write a
  layout (`docs/layouts/README.md`) rather than code that draws streets,
  and run it with `live-city layout`. A scenario can `include_str!` one.
- Small PRs, one feature each, with a description of the scenario evidence.
