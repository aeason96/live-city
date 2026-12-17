# Live City design

The living version of this spec is a Claude Doc in the project; this file is
the copy agents work from. Keep them in sync when the design changes.

## Vision and pillars

The simulation is the product. Every person and vehicle makes believable
trips, and the city grows from what the player builds and the rules they set,
not from painted zones.

1. **Realism of movement.** Agents choose when, where and how to travel by
   comparing door-to-door generalized cost. Routes are true fastest paths and
   congestion changes them.
2. **Zoneless, mixed-use growth.** Uses emerge from accessibility and demand.
3. **Every mode is first class.** Walk, bike, bus, tram, metro, rail, car and
   highway share one network.
4. **Policies with measurable effects.** Each policy is an input the model
   reads; its effect is proven by a scenario.
5. **Built almost entirely by agents.** Verification by numbers.

Out of scope for now: detailed graphics, disasters, multiplayer, modding.

## Simulation model

- **Network:** one directed sparse graph in CSR form. Edges carry allowed
  modes, length, speed, capacity, lanes. Transit lines are timetabled routes
  joined to walking by stop/transfer edges. Parking is an edge between car and
  walk layers.
- **Agents:** citizens with home, job/school and a daily activity chain;
  households with income, car ownership, size. Firms hire, need customers and
  deliveries, and generate freight trips.
- **Choice:** destination, departure time and mode chosen together by logit
  over generalized cost
  `C = bt*t_in_vehicle + bw*t_walk_wait + bx*n_transfers + fare + parking + tolls + fuel`,
  with weights varying by household.
- **Routing:** customizable contraction hierarchies for car/walk/bike (weights
  updated with congestion without rebuild); RAPTOR or CSA for transit.
  Target < 1 ms per query on a 100k-node network.
- **Movement:** mesoscopic queue model per road (capacity, travel time,
  spillback), signalised/yield intersections; pedestrians on sidewalks and
  plazas with capacity. Visual motion interpolated only on screen.
- **Day-to-day learning:** each simulated day a share of agents replans from
  experienced travel times; the city converges to an equilibrium, including
  induced demand.

## Terrain

- Land is a height grid with a water depth per point (`lc_network::terrain`).
  A blank map can be generated as flat land, rolling hills, a river valley,
  lakes, highlands or a coast, from a seed; generation is deterministic.
- Rivers meander edge to edge and only ever flow downhill, carving their
  valley; lakes and the sea fill everything below a water table.
- Streets follow the ground. A street over water is a bridge: its deck
  stands 6 m above the water, nothing faces it, and the city pays bridge
  upkeep (about 8 times a road's per lane-km) for all of it.
- Slopes change travel: walking follows Tobler's hiking function and each
  1% of climb adds about 15% to cycling time; driving is unaffected.
- Bridge approaches climb on embankments no steeper than 6%.
- The city grades the ground to its streets (`lc_network::graded`,
  `City::graded_ground`): on a grid twice as fine as the terrain, with
  smooth shores, the ground under a street takes the street's height
  (junctions level, streets easing into them) and blends back to the
  natural slope over 16 m, in cuttings and on embankments. After an edit
  only the ground near changed streets is graded again (oracle test
  against grading everything). Lots are judged too steep on this ground
  (and kept out of the water as far as it reaches on the terrain grid),
  and the viewer draws exactly it, so what the player sees is what the
  city builds on. Scenario `the_city_grades_its_own_ground`.
- The viewer's demo town is generated on the chosen land (`lc_sim::demo`),
  laid out like a town that grew rather than one grid: around the flattest
  dry spot, an old town (a built-up market square, straight gate
  streets and gently curving lanes, a lane halfway out, alleys in the
  outer blocks) inside a ring boulevard; 5 to 7 radial boulevards
  out to the edge, crossing an outer ring avenue at roundabouts (no
  signals); between the boulevards, districts each with their own layout
  (a grid lined up with a boulevard or the centre, arcs round the centre,
  gently curving suburban streets, an alley down every block, or on a
  hillside streets along the contours); and a car-free promenade along
  any shore in town. Streets only where the grade is at most 12%, avenues
  bridging water up to 300 m, one connected piece, trams out along the
  boulevards and round the old town, buses round the outer ring and
  across town. The classic flat grid town stays for tests and benchmarks.
- No lot is laid out on water or on ground steeper than 30%. Developers pay
  1% more construction cost per 1% of grade under the lot.

## Land development without zoning

- Player builds streets (alley to highway), paths, plazas, parks, public
  buildings, transit, optional lot lines. Blocks split into parcels
  automatically.
- Streets can be drawn straight, as a curve (start, bend point, end; the
  next curve carries on smoothly), freeform through clicked points, or as
  a circle. A curve becomes a chain of short straight streets that turn
  at most 10 degrees at each node and are at least 6 m long
  (`lc_network::curve`), so routes, travel times, lots and traffic all
  use the curve's true length; a ring road is lined with lots like any
  street. Drawing snaps to nodes, then to points on streets, then to 15°
  angle guides from the street being left, then to the grid.
- Street kinds: local street, avenue, expressway, car-free street (wide,
  paved, with trees) and alley. A car-free street is a trail, like a
  greenway or a promenade: no lot faces it, so buildings front the
  streets either side and back onto it (as with an expressway). A lane
  lined with doors is an alley. Where a car-free street meets another
  street it opens onto that street's sidewalk, like an alley's mouth. An alley is a narrow lane between
  buildings, about 4 m wall to wall like a Tokyo yokocho: walking and
  cycling only (bikes at most 11 km/h), no trees, shopfronts right at the
  paving. Lots along an alley are about 7 m wide instead of 14 m, so it
  fills with many small buildings and small shops and bars. No van can
  enter, so no workshop or depot is built facing one. Buildings on alley
  lots are drawn as lane buildings, after Beijing's hutongs and Seoul's
  alley quarters (courtyard houses, walk-ups with rooftop water tanks,
  shophouses, snack stalls and cafés), plainer or smarter with how well
  off the neighbourhood is (`City::area_wealth`: how the mean income of
  households within about 200 m ranks across the town). Looks only.
- Built lots stay put when the streets change. Only buildings that a new
  street physically runs through are demolished (for an alley through a
  block, the one or two at each end where it meets a street); the free
  land around them is cut into lots afresh.
- **Accessibility** per parcel: jobs, people, shops, services reachable in
  10/20/30 minutes by each mode, computed by the routing engine.
- **Land value** from accessibility, amenities, noise/pollution, neighbours.
- **Passing trade.** Each traffic day counts the people who walk along
  every street and alley (`foot::walk_volume`, averaged with earlier
  days). Shop rent on a lot rises with each doubling of the people
  walking past its door (`Market::rent_per_passer_doubling`), so the
  streets and alleys people actually walk fill with shops, bars and
  eateries.
- **Parks.** The player turns lots into parks with the Park tool (click a
  lot, or drag across several; the Clear park tool gives one back). A
  park is land the city keeps (`lc_land::Public::Park`): developers never
  buy or replace it. Painting (a drag) only takes empty lots and open
  ground (`City::paint_park`) and never knocks anything down; replacing a
  building with a park, or a public building, is asked for lot by lot, a
  second click in the viewer (scenario
  `park_strokes_never_take_buildings_down`). Homes within a short
  walk earn more rent (`develop::PARK_RENT` per m² for a park scoring 1 in
  `Location::walk_parks`: a half-hectare park by the door, counting 37%
  at 6 generalised minutes' walk and nothing past 20), parks draw leisure
  trips (`PARK_VISITS_PER_M2`), and the city pays upkeep per m²
  (`Costs::park_m2_year`). Scenario `parks_lift_nearby_rents`. Park lots
  that touch are drawn as one park: one lawn, paths linking every lot
  and entering at the ends of each run, a clearing (a pond in a park of
  2,500 m² or more) placed where it fits wholly inside the park, shore
  path and benches included (`viewer/src/parkHeart.ts`). Dragging on from a park spreads it over open ground
  off the lots with a round brush 16 m across: across gaps between lots,
  back from any street, or on its own in a block's empty middle. Park on
  open ground is kept as exact shapes (`lc_land::OpenPark`, polygons
  with holes, joined and cut with `geo`), not a raster: the brush takes
  only ground no lot, street band, station or water holds, so its edge
  runs exactly along theirs and the viewer draws one seamless lawn. Each
  shape counts as park at the street corners nearest its parts (shares
  by 5 m samples). A new street cuts its band out of the shapes; a new
  lot standing mostly on them is park and the rest of the shape keeps
  off it; a park or public building whose lot a new street cuts moves
  onto the lots left on its ground (scenarios
  `parks_spread_over_open_ground`, `parks_survive_a_street_drawn_through_them`).
- **Public buildings.** Schools, libraries and clinics go on a lot with
  their own tools (click again to take one down; on a built lot, the
  first click asks for a second before anything comes down). They are civic floor
  space the city keeps (`Public::School`, `Library`, `Clinic`): pupils go
  to the school nearest their home, libraries and clinics take errands
  (libraries visitors too), their staff are jobs newcomers fill, homes
  within a walk earn `develop::SERVICE_RENT` per point of
  `Location::walk_services` (2,000 m² by the door scores 1; 37% at 10
  generalised minutes, nothing past 30), and the city pays
  `Costs::civic_m2_year` to run them. Scenario
  `public_buildings_serve_their_neighbourhoods`. Each has a model of its
  own (`viewer/src/publics.ts`, gallery section "Public buildings"): a
  brick school with a bell cupola and a playground, a stone library with
  a columned porch and a reading garden, a white clinic with a lit green
  cross and an ambulance bay; building records carry the kind.
- **Traffic noise.** Every car street is a row of point sources
  (`crates/sim/src/noise.rs`): its level at 10 m is 28 + 10·log10(vehicles
  a day) + 25·log10(speed/50) dB, from yesterday's simulated traffic plus
  each kind's usual through traffic (local 30, avenue 1,500, expressway
  20,000 a day), falling off as a line source with 0.01 dB/m of ground
  and buildings, out to 400 m, over a 40 dB background. Each street
  corner gets `Location::noise_db`; above `develop::QUIET_DB` (60 dB)
  every dB takes `NOISE_RENT_PER_DB` (0.6) off a m² of home's yearly rent,
  after the margin, so the loudest corner is still worth less than a
  quiet one with the same access (about 0.6% per dB, near the middle of what hedonic
  studies find). The lot inspector shows a lot's noise. Scenario
  `expressway_noise_lowers_nearby_rents`.
- **Developer agents** pick the best-return project per parcel (e.g. shop with
  flats above, office tower, workshop) given land value, demand per use,
  construction cost and policy limits. Mixed use is a normal outcome.
- **Demand** from households and firms; unmet demand raises rents, which
  triggers building.
- **Third spaces** (plazas, parks, cafes, libraries, markets) are destinations
  in activity chains; their use raises land value and happiness.
- **One record of the ground.** Streets, stations, lots (empty, built, or kept
  by the city as a park or public building) and park on open ground each
  claim ground. `lc_land::ground` holds every claim in one spatial index, and
  one table (`lc_land::ground::rule`) says for every pair whether a new claim
  takes the ground or is blocked: a street can be drawn through anything (lots
  are cut afresh, the city's parks and public buildings move onto what is
  left), a station buys out empty and built lots but never takes a park, a
  public building or another station, and park only goes on open ground. A
  new tool adds its claim to the record and a row to the table, not checks of
  its own. Scenario `the_city_keeps_its_own_ground`.
- **Lots are cut afresh only near an edit.** The city remembers the street
  sides and station footprints it last cut lots for (`City::laid_out`). An
  edit compares them with the new ones, and only land within reach of a
  change (a lot's greatest depth plus a courtyard behind the changed
  frontage) is cut again; every lot beyond keeps its exact shape, and the
  sides of re-cut lots are re-laid whole so frontage is covered as fully as a
  city-wide cut; empty lots further off that a new street closed a block
  behind reach as deep as a fresh cut would make them
  (`lc_land::lots::frontage_lots_where`, oracle tests in
  `local_layout_tests`). A new terrain re-cuts everything. Scenario
  `an_edit_recuts_only_the_land_near_it`.

## Economy and policies

Budget: property, sales, income taxes, fares, tolls, parking fees vs.
construction, maintenance per km, transit operations per vehicle-hour,
services.

| Policy | Model input it changes |
| --- | --- |
| Parking minimums | Developer cost and lot space |
| Height / floor-area limits | Developer project options |
| Setbacks, lot coverage | Developer project options |
| Transit fares, frequency | Transit generalized cost |
| Congestion pricing, tolls | Car generalized cost on priced edges |
| Speed limits, car-free streets | Edge speeds and allowed modes |
| Property / land value tax | Developer returns, household budgets |
| Rent control, affordable quotas | Location choice, developer returns |
| Fuel tax, EV incentives | Car trip cost, pollution |

Metrics: mode share, average commute, jobs reachable in 30 min, rent vs
income, budget per km of infrastructure, emissions, safety, happiness.

## Architecture

One Rust core, compiled natively for the headless runner/tests and to WASM
for the browser viewer. The viewer only draws and sends commands; it reads a
compact snapshot of positions from WASM memory each frame. Fixed 1 s movement
tick; planning once per simulated day. City state serializes to a save file
that doubles as a reproducible bug report (`lc_sim::save`): the whole
`City` as MessagePack with named fields, deflated, behind a magic number,
a format version and a short readable label. A loaded city carries on
exactly as the saved one would have (scenario
`saved_city_resumes_exactly`). Whatever can be worked out again is left
out: the walking and cycling routers, today's planned trips and recorded
traffic (the viewer plans today again on load with `City::replay_today`,
which learns nothing from it), and generated land (stored as its seed and
landform). A 50-day demo town saves to about 0.8 MB. The undo history is
not saved. The viewer autosaves
to the browser and can download and open save files. A layout file
(`lc_sim::layout`, examples in `docs/layouts/`) is the readable JSON of
what was laid out (land by landform and seed, streets, stations, lines,
lights, policies): agents write one to make a test map and run it
headless with `live-city layout`.

## Day and night (viewer)

The viewer lights the town for the clock (`viewer/src/daylight.ts`, tested
by `viewer/test/daylight.mjs`). The sun follows its real path for a
temperate town (45° N, a late-April day, solar noon at 12:30): it rises in
the east about 05:40 and sets in the west about 19:20, its light reddening
and shadows lengthening as it goes down; the sky runs through sunset and
twilight to a night sky with stars and a moon, whose light is dim and
blue. After dark the city lights up: windows by who is in (homes in the
early morning and evening, shops while open, offices in the working day,
one window at a time so the share lit matches), street lamps by street
kind with pools of light on the ground, headlights and tail lights with
beams on the road, lit transit windows, shop signs, izakaya lanterns and
doors. All of it is drawn by the materials' own shaders from a few shared
values, so night adds no lights and almost no draw calls, and a paused
clock still draws nothing. Rendering only: no simulation rule reads it.

## Workflow

Unit + oracle tests, scenario tests with realistic expected outcomes
(growth scenarios on several seeds, checked on the mean and kept within
recorded bands so side effects show in review),
benchmarks with budgets (10k / 100k / 1M agents), determinism via seeds,
headless runner emitting JSON metrics, screenshot checks for the viewer,
GitHub Actions CI on every PR, small single-feature PRs.

## Milestones

1. Spec and repo (this skeleton, CI green).
2. Headless sim core: network, CH, transit router, agents, mode choice,
   congestion, replanning. Done when 100k agents simulate a day in < 1 min
   and movement scenarios pass.
3. Growth and policies. Done when each policy has a passing before/after
   scenario.
4. Viewer and build tools: draw streets, paths, plazas, transit; set
   policies; overlays. Done when a small town can be built and watched grow.

## Decisions

- City size: first sim core targets 100k agents; fall back to 50k only if
  performance requires it.
- Time scale: one in-game day in about 10 real minutes, with fast-forward.
- Sandbox mode first; budget constraints and goals later.
- Follow-a-citizen inspection is a nice-to-have, not required for the first
  viewer.
