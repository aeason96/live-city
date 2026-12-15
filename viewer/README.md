# Viewer

Browser 3D viewer (TypeScript + Three.js) over the Rust core compiled to
WebAssembly. See `docs/design.md`, milestone 4.

Playable online at https://aeason96.github.io/live-city-public/ . The
`Pages` workflow (`.github/workflows/pages.yml`) rebuilds it on every push to
`main` and pushes the built site to the `gh-pages` branch of the public repo
`aeason96/live-city-public`.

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

Drag to pan, right-drag to rotate, scroll to zoom. **Grow** advances one
day at a time (developers build, people move in). **Run a traffic day** plans
everyone's trips and drives them; streets are then coloured by car volume
(grey = unused, green to red = busiest). Add `?seed=N` to the URL for a
different town. The simulation runs in a Web Worker.
