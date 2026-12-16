# Layout files

A layout file is the part of a city someone lays out, as readable JSON:
the land, streets, stations, transit lines, traffic lights and policies.
Nothing that grows (buildings, people) is in it: a layout builds a town on
day 0, which then grows like any other. The format is documented at the
top of `crates/sim/src/layout.rs`.

Use them to make test maps and scenarios quickly:

```sh
# Build a layout and run 10 days headless, one JSON line of metrics per day;
# keep the result as a save (.livecity) or as a layout again (.json).
cargo run --release -p lc-runner -- layout docs/layouts/hills-grid-tram.json 10 out.livecity

# The layout of any city: a viewer download, or a demo town.
cargo run --release -p lc-runner -- export-layout town.livecity town.json
cargo run --release -p lc-runner -- new-demo demo.json 2 7 0
```

In code, `lc_sim::layout::build_json(json)` gives a `City` (scenarios can
`include_str!` a file from here), and `lc_sim::layout::to_json(&city, name)`
writes one. In the viewer, **Download layout** saves the city on screen as
a layout and **Open file** opens one.

Hand-written layouts can draw roads as shapes (`straight`, `bend`,
`freeform`, `circle`) and give stations and stops as `[x, y]` points (the
nearest junction within 30 m); exported layouts list the street map's
nodes and streets exactly. The viewer's map is the square from (0, 0) to
(6000, 6000) metres.

Every `.json` file here must build: `cargo test -p lc-sim layout` checks.

## Showcase cities

`showcase/` holds the start menu's showcase cities (see
`crates/sim/src/showcase.rs`): each was laid out by the demo generator in
a style of its own and written here with `live-city showcase-layouts
docs/layouts/showcase`. These files are the source of truth: the site's
deploy grows each one with `live-city showcase-saves docs/layouts/showcase
viewer/public/showcase` into the save the start menu opens at once.
