// A gallery of every model the viewer draws: building types, construction
// stages, vehicles and people, each built by the same code the city view
// uses (buildings.ts, vehicles.ts), so a change to a model shows here and
// in the game alike. Each model has a short id (H3, O2, ...) so it can be
// named in comments and change requests. No rules here.
import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { LANE, PALETTES, PARKING, PUBLIC, STRIDE, Site, WEALTH, buildBuildings } from "./buildings";
import { CARRIAGEWAY_M, SIDEWALK_M, SURFACE_Y } from "./roads";
import {
  CLOTHES,
  PAINT,
  PERSON_MAX_SCALE,
  PERSON_LIFE_WITHIN_M,
  TRANSIT,
  VEHICLE_LIFE_WITHIN_M,
  VEHICLE_MAX_SCALE,
  bikeOffsetM,
  carGeometry,
  personGeometry,
  transitGeometry,
  transitStyle,
  walkOffsetM,
} from "./vehicles";
import { MeshBuilder as MeshBuilderEmpty } from "./mesh";
import { busStation, busStop, metroStop, subwayStation, tramStation, tramStop, tramTrack } from "./stations";

type Ground = (x: number, y: number) => number;

/** Floor m² per use, as fractions of the total: housing, retail, office, workshop, civic. */
type Mix = [number, number, number, number, number];

interface Model {
  id: string;
  name: string;
  note: string;
  /** Builds the model for colour variant `v`; `p` is construction progress where it applies. */
  make: (v: number, p: number) => Built;
  /** How many colour variants to offer. */
  variants: number;
  /** Shows a construction progress slider, starting at this value. */
  progress?: number;
}

interface Built {
  object: THREE.Object3D;
  ground?: Ground;
  /** Half the size of the ground square under it (m). */
  pad: number;
  dispose: () => void;
  /** Shows construction progress `p` without rebuilding. */
  progress?: (p: number) => void;
}

interface Category {
  key: string;
  title: string;
  blurb: string;
  models: Model[];
}

/** Centres a lot on the scene origin: x east, y north, front edge along x. */
const toScene = (x: number, y: number): [number, number] => [x, -y];

/**
 * A building record (see buildings.ts STRIDE) for a lot `w` m along the
 * street and `d` m deep, centred on the origin. `v` shifts the lot, which
 * changes the colours and details the building code picks for it.
 */
function record(w: number, d: number, floors: number, mix: Mix, v: number, fill = 1, wealth = 0.5, lane = false, own = 0, parking = 0): Float32Array {
  const r = new Float32Array(STRIDE);
  r[WEALTH] = wealth;
  r[LANE] = lane ? 1 : 0;
  r[PUBLIC] = own;
  r[PARKING] = parking;
  const ox = 1000 * v;
  // Shift far away for the hash, then draw back to the origin in toScene.
  r.set([-w / 2 + ox, -d / 2, w / 2 + ox, -d / 2, d, w * d * fill, floors]);
  const area = w * d * fill * floors;
  mix.forEach((m, i) => (r[7 + i] = m * area));
  return r;
}

function lotScene(v: number): (x: number, y: number) => [number, number] {
  return (x, y) => toScene(x - 1000 * v, y);
}

function building(
  w: number,
  d: number,
  floors: number,
  mix: Mix,
  opts: { fill?: number; ground?: Ground; style?: string; wealth?: number; lane?: boolean; public?: number; parking?: number } = {},
) {
  return (v: number): Built => {
    const ground: Ground | undefined = opts.ground && ((x, y) => opts.ground!(x - 1000 * v, y));
    const object = buildBuildings(record(w, d, floors, mix, v, opts.fill, opts.wealth, opts.lane, opts.public, opts.parking), lotScene(v), ground, opts.style);
    return { object, ground: opts.ground, pad: Math.max(w, d) / 2 + 6, dispose: () => disposeMeshes(object) };
  };
}

/**
 * `n` single-storey shops with car spaces on neighbouring `w` m lots, as a
 * town lays them out, each picking its own roadside style: they line up
 * into a strip with one long car park.
 */
function roadsideRow(n: number, w: number, d: number) {
  return (v: number): Built => {
    const all = new Float32Array(n * STRIDE);
    for (let i = 0; i < n; i++) {
      const r = record(w, d, 1, R, v, 0.7, 0.5, false, 0, 4);
      // Step along the street; each lot's place picks its style and colours.
      for (const k of [0, 2]) r[k] += (i - (n - 1) / 2) * w;
      all.set(r, i * STRIDE);
    }
    const object = buildBuildings(all, lotScene(v));
    return { object, pad: (n * w) / 2 + 6, dispose: () => disposeMeshes(object) };
  };
}

function site(w: number, d: number, floors: number, mix: Mix, fill = 1) {
  return (v: number, p: number): Built => {
    const s = new Site(record(w, d, floors, mix, v, fill), lotScene(v), () => 0);
    s.set(p);
    return { object: s.group, pad: Math.max(w, d) / 2 + 10, dispose: () => s.dispose(), progress: (q) => s.set(q) };
  };
}

function disposeMeshes(o: THREE.Object3D) {
  o.traverse((m) => {
    if (m instanceof THREE.Mesh) m.geometry.dispose();
  });
}

const vehicleMat = (color: THREE.Color) => new THREE.MeshLambertMaterial({ vertexColors: true, color });

/** One mesh with a tint, as the city's instanced meshes draw it. */
function tinted(geo: THREE.BufferGeometry, color: THREE.Color, scale?: THREE.Vector3): Built {
  const mesh = new THREE.Mesh(geo, vehicleMat(color));
  if (scale) mesh.scale.copy(scale);
  mesh.castShadow = true;
  const box = new THREE.Box3().setFromObject(mesh);
  mesh.position.x = -(box.min.x + box.max.x) / 2;
  const size = box.getSize(new THREE.Vector3());
  return {
    object: mesh,
    pad: size.x / 2 + 3,
    dispose: () => {
      geo.dispose();
      (mesh.material as THREE.Material).dispose();
    },
  };
}

const transit = (kind: number) => (): Built => {
  const s = new THREE.Vector3();
  const c = new THREE.Color();
  transitStyle(kind, s, c);
  return tinted(transitGeometry(), c, s);
};

/** Line colours to try transit models in. */
const ACCENTS = [0x16a085, 0xc0392b, 0x2e86c1, 0x8e44ad, 0xd68910].map((c) => new THREE.Color(c));

/**
 * A transit model beside a stretch of local street, placed as the city view
 * places it: x along the street, the model out from the right-hand kerb.
 * With `vehicle`, one stands at the stop the way it does between trips.
 */
const onStreet = (make: (accent: THREE.Color) => THREE.BufferGeometry, vehicle?: number, track = false) => (v: number): Built => {
  const group = new THREE.Group();
  const kerb = CARRIAGEWAY_M[1] / 2;
  const model = new THREE.Mesh(make(ACCENTS[v % ACCENTS.length]), new THREE.MeshLambertMaterial({ vertexColors: true }));
  model.castShadow = true;
  model.receiveShadow = true;
  // Scene z is minus y: the model's right-hand side (its +z) faces away from the street at y = kerb.
  model.position.set(0, 0, kerb);
  group.add(model);
  const box = new THREE.Box3().setFromObject(model);
  const [x0, x1] = [Math.min(box.min.x, -20) - 6, Math.max(box.max.x, 10) + 6];
  const strip = (z0: number, z1: number, color: number, top: number) => {
    const m = new THREE.Mesh(new THREE.BoxGeometry(x1 - x0, top, z1 - z0).translate((x0 + x1) / 2, top / 2, (z0 + z1) / 2), new THREE.MeshLambertMaterial({ color }));
    m.receiveShadow = true;
    group.add(m);
  };
  strip(-kerb, kerb, 0x55595e, SURFACE_Y.road - 0.02);
  strip(-kerb - SIDEWALK_M[1], -kerb, 0xbdbab2, SURFACE_Y.side);
  if (track) {
    const t = new THREE.Mesh(tramTrack([[x0, 0], [x1, 0]], SURFACE_Y.road - 0.02), new THREE.MeshLambertMaterial({ vertexColors: true }));
    group.add(t);
  }
  if (vehicle !== undefined) {
    const sc = new THREE.Vector3();
    const c = new THREE.Color();
    transitStyle(vehicle, sc, c);
    const m = new THREE.Mesh(transitGeometry(), vehicleMat(c));
    m.scale.copy(sc);
    m.position.set(0, SURFACE_Y.road, kerb - 1);
    m.castShadow = true;
    group.add(m);
  }
  group.position.x = -(x0 + x1) / 2;
  // Turned round so the street is in front, toward the camera.
  const outer = new THREE.Group();
  outer.add(group);
  outer.rotation.y = Math.PI;
  return { object: outer, pad: Math.max((x1 - x0) / 2, box.max.z) + 4, dispose: () => disposeMeshes(outer) };
};

/**
 * A scale check: flats over shops on a local street, with people on the
 * sidewalk under the awnings, a cyclist, a car and a bus, all placed where
 * the city view puts them and all life size.
 */
function streetScene(v: number): Built {
  const [w, d] = [20, 14];
  const group = new THREE.Group();
  const shops = buildBuildings(record(w, d, 5, [0.75, 0.25, 0, 0, 0], v), lotScene(v), undefined, "block");
  group.add(shops);
  // The lot's front edge is at y = -d/2; the street's centre line 6.5 m
  // in front of it (lots start behind the sidewalk). Scene z is minus y.
  const c = -d / 2 - 6.5;
  const half = CARRIAGEWAY_M[1] / 2;
  const strip = (y0: number, y1: number, color: number, top: number) => {
    const m = new THREE.Mesh(
      new THREE.BoxGeometry(w + 12, top + 0.04, y1 - y0).translate(0, top / 2 - 0.02, -(y0 + y1) / 2),
      new THREE.MeshLambertMaterial({ color }),
    );
    m.receiveShadow = true;
    group.add(m);
  };
  strip(c - half, c + half, 0x55595e, SURFACE_Y.road);
  strip(c + half, c + half + SIDEWALK_M[1], 0xbdbab2, SURFACE_Y.side);
  strip(c - half - SIDEWALK_M[1], c - half, 0xbdbab2, SURFACE_Y.side);
  const add = (geo: THREE.BufferGeometry, color: THREE.Color, x: number, y: number, west: boolean, scale?: THREE.Vector3) => {
    const m = new THREE.Mesh(geo, vehicleMat(color));
    // Walkers stand on the sidewalk, wheels on the road.
    m.position.set(x, Math.abs(y - c) > half ? SURFACE_Y.side : SURFACE_Y.road, -y);
    m.rotation.y = west ? Math.PI : 0;
    if (scale) m.scale.copy(scale);
    m.castShadow = true;
    group.add(m);
  };
  // Everyone keeps right: westbound on the shop side, eastbound across.
  for (let i = 0; i < 10; i++) {
    const west = i % 3 !== 2;
    const right = walkOffsetM(1, (i * 0.37) % 1);
    add(personGeometry(false), CLOTHES[(i * 3 + v) % CLOTHES.length], -9 + i * 2.1, west ? c + right : c - right, west);
  }
  add(personGeometry(true), CLOTHES[(v + 5) % CLOTHES.length], 1, c - bikeOffsetM(1), false);
  add(carGeometry(), PAINT[(v * 5 + 3) % PAINT.length], 4, c + 2.2, true);
  const bs = new THREE.Vector3();
  const bc = new THREE.Color();
  transitStyle(0, bs, bc);
  add(transitGeometry(), bc, -9, c - 2.2, false, bs);
  return { object: group, pad: w / 2 + 8, dispose: () => disposeMeshes(group) };
}

const H: Mix = [1, 0, 0, 0, 0];
const R: Mix = [0, 1, 0, 0, 0];
const O: Mix = [0, 0, 1, 0, 0];
const W: Mix = [0, 0, 0, 1, 0];
const C: Mix = [0, 0, 0, 0, 1];
// The front of a lot is at y < 0; this ground falls away behind it.
const slope: Ground = (_x, y) => -0.18 * y;

const CATEGORIES: Category[] = [
  {
    key: "houses",
    title: "Houses",
    blurb: "A home is 75 m² of floor space, as the simulation counts them. One or two homes make a detached house, set back behind a yard with a driveway.",
    models: [
      { id: "H1", name: "Cottage", note: "Pitched roof, usually a wing with its gable to the street, porch, garage on half.", make: building(16, 28, 1, H, { fill: 110 / 448, style: "cottage" }), variants: 8 },
      { id: "H2", name: "Cottage, two storeys", note: "The drive is on the left or the right.", make: building(16, 28, 2, H, { fill: 80 / 448, style: "cottage" }), variants: 8 },
      { id: "H3", name: "Craftsman bungalow", note: "After the American Arts and Crafts house: low wide gable, deep eaves, a porch on tapered posts over stone piers, a dormer.", make: building(16, 28, 2, H, { fill: 85 / 448, style: "craftsman" }), variants: 6 },
      { id: "H4", name: "Modern house", note: "Flat-roofed boxes, the upper one cantilevered over a glass ground floor, and a carport.", make: building(16, 28, 2, H, { fill: 80 / 448, style: "modern-house" }), variants: 6 },
      { id: "H5", name: "Modern house, one storey", note: "A single glass-and-render box under a floating roof.", make: building(16, 28, 1, H, { fill: 120 / 448, style: "modern-house" }), variants: 6 },
      { id: "H6", name: "House on a slope", note: "The ground falls away behind; a stone plinth carries the house.", make: building(16, 28, 1, H, { fill: 110 / 448, ground: slope, style: "cottage" }), variants: 4 },
    ],
  },
  {
    key: "rows",
    title: "Rows of houses",
    blurb: "A few homes side by side, each its own house with its own front door.",
    models: [
      { id: "R1", name: "Terraced houses", note: "English terrace: pitched roofs, some gables to the street, doors alternating.", make: building(20, 28, 2, H, { fill: 150 / 560, style: "terrace" }), variants: 6 },
      { id: "R2", name: "Brownstones", note: "New York rowhouses: brown stone, heavy cornices, a stoop up to a raised door, bay windows on some.", make: building(20, 28, 2, H, { fill: 150 / 560, style: "brownstone" }), variants: 6 },
      { id: "R3", name: "Canal houses", note: "Amsterdam: tall narrow brick, stepped or neck gables to the street, a hoist beam at the top.", make: building(18, 28, 3, H, { fill: 100 / 504, style: "canal-house" }), variants: 6 },
    ],
  },
  {
    key: "flats",
    title: "Flats",
    blurb: "Many homes under one roof with a shared entrance. Most housing in the city is this.",
    models: [
      { id: "F1", name: "Small apartment house", note: "Seven homes on a typical 14 m lot, two storeys, hipped roof.", make: building(14, 28, 2, H, { fill: 0.7, style: "block" }), variants: 6 },
      { id: "F2", name: "Balcony block, four storeys", note: "Balconied windows, a cornice and roof plant.", make: building(20, 14, 4, H, { style: "block" }), variants: 6 },
      { id: "F3", name: "Balcony block over shops", note: "When a fifth of the ground floor is retail, it gets a shop front and awning.", make: building(20, 14, 5, [0.75, 0.25, 0, 0, 0], { style: "block" }), variants: 6 },
      { id: "F4", name: "Haussmann block", note: "Paris: cream stone, iron balconies on the second and top floors, a zinc mansard with dormers, chimney stacks.", make: building(24, 16, 7, H, { style: "haussmann" }), variants: 4 },
      { id: "F5", name: "Haussmann block over shops", note: "The same, with shops on the boulevard.", make: building(30, 16, 6, [0.8, 0.2, 0, 0, 0], { style: "haussmann" }), variants: 4 },
      { id: "F6", name: "Modernist slab", note: "After Le Corbusier: raised on pilotis, ribbon windows, a roof terrace, bays in primary colours.", make: building(36, 14, 9, H, { style: "modernist" }), variants: 4 },
      { id: "F7", name: "Residential tower", note: "A podium, a slimmer tower with balconies wrapping its corners, an open frame on top.", make: building(30, 30, 22, H, { style: "res-tower" }), variants: 4 },
    ],
  },
  {
    key: "shops",
    title: "Shops",
    blurb: "Shop windows at street level, so they read as shops from any distance.",
    models: [
      { id: "S1", name: "Corner shop", note: "Tall glass front, door and striped awning.", make: building(10, 14, 1, R, { style: "high-street" }), variants: 6 },
      { id: "S2", name: "Shop with rooms above", note: "Retail on two storeys.", make: building(14, 16, 2, R, { style: "high-street" }), variants: 6 },
      { id: "S3", name: "Shopping hall", note: "A big single-storey hall on a 40 m lot.", make: building(40, 30, 1, R, { style: "high-street" }), variants: 6 },
      { id: "S4", name: "Main-street false front", note: "Old American main street: a square parapet rising above the roof, cornice and a painted sign band.", make: building(10, 18, 1, R, { style: "false-front" }), variants: 6 },
      { id: "S5", name: "Brick main-street shop", note: "Two storeys of brick behind the false front.", make: building(12, 18, 2, R, { style: "false-front" }), variants: 6 },
      { id: "S6", name: "Glass pavilion", note: "Mid-century modern: glass walls under a thin roof that floats out past them.", make: building(20, 16, 1, R, { style: "pavilion" }), variants: 4 },
      { id: "S9", name: "Strip shops", note: "Small-town America: shop units under a covered walk, each with its own lit sign, behind a car park, on a single-storey shop lot that provides car spaces.", make: building(14, 28, 1, R, { fill: 0.7, style: "strip-shops", parking: 4 }), variants: 6 },
      { id: "S10", name: "Strip mall", note: "Four neighbouring roadside lots, each picking its own style: units wall to wall with one long car park, now and then a gas station or diner among them.", make: roadsideRow(4, 14, 28), variants: 6 },
      { id: "S11", name: "Gas station", note: "Pump islands under a flat canopy with a lit band in the brand's colour, a little store at the back, a price sign at the street.", make: building(16, 30, 1, R, { fill: 0.6, style: "gas-station", parking: 4 }), variants: 5 },
      { id: "S12", name: "Roadside diner", note: "A stainless-steel dining car with a coloured band and a curved roof, the kitchen behind, a car park and a tall sign.", make: building(16, 28, 1, R, { fill: 0.6, style: "diner", parking: 4 }), variants: 6 },
      { id: "S7", name: "Yokocho izakaya", note: "A lane bar on a 7 m alley lot: timber front, noren curtain, red paper lanterns under a shallow eave, a vertical sign.", make: building(7, 12, 1, R, { style: "izakaya" }), variants: 6 },
      { id: "S8", name: "Izakaya with rooms above", note: "Two floors over the bar, as in Tokyo's Omoide Yokocho.", make: building(6, 12, 3, R, { style: "izakaya" }), variants: 6 },
    ],
  },
  {
    key: "lanes",
    title: "Lanes",
    blurb: "Small buildings packed along alleys, after Beijing's hutongs and Seoul's alley quarters, on the narrow 7 m lots alleys get. Each is plainer or smarter with how well off its neighbourhood is: poor, middling or rich.",
    models: [
      { id: "L1", name: "Courtyard house, poor quarter", note: "A grey brick wall to the lane with a small tiled gate; the court behind is filled with a lean-to, a bicycle and laundry.", make: building(7, 24, 1, H, { fill: 0.45, style: "courtyard", wealth: 0.1, lane: true }), variants: 6 },
      { id: "L2", name: "Courtyard house, rich quarter", note: "The same plan kept clear: a tree in the court, red lanterns at the lacquered gate, glass across the hall.", make: building(7, 24, 1, H, { fill: 0.45, style: "courtyard", wealth: 0.9, lane: true }), variants: 6 },
      { id: "L3", name: "Lane walk-up, poor quarter", note: "Three storeys of faded render or red brick, balconies hung with laundry, air conditioners, a green water tank and a shed on the roof.", make: building(7, 14, 3, H, { style: "lane-house", wealth: 0.1, lane: true }), variants: 6 },
      { id: "L4", name: "Lane walk-up, middling", note: "Plainer and tidier: render or brick, a water tank on stilts.", make: building(7, 14, 4, H, { style: "lane-house", wealth: 0.5, lane: true }), variants: 6 },
      { id: "L5", name: "Lane walk-up, rich quarter", note: "Fresh render or charcoal, timber screens over the windows, glass balconies and a roof terrace with planters and a parasol.", make: building(7, 14, 3, H, { style: "lane-house", wealth: 0.9, lane: true }), variants: 6 },
      { id: "L6", name: "Shophouse, poor quarter", note: "A shop open to the lane under its rolled-up shutter, a tarpaulin awning, crates and stools on the paving, homes above.", make: building(7, 14, 3, [0.65, 0.35, 0, 0, 0], { style: "shophouse", wealth: 0.1, lane: true }), variants: 6 },
      { id: "L7", name: "Shophouse, rich quarter", note: "A timber-framed glass front with a lit room behind, planters, a string of lights, a roof terrace.", make: building(7, 14, 3, [0.65, 0.35, 0, 0, 0], { style: "shophouse", wealth: 0.9, lane: true }), variants: 6 },
      { id: "L8", name: "Two-storey lane shop", note: "Shop space on both floors, with a sign board and awning.", make: building(6, 12, 2, R, { style: "shophouse", wealth: 0.5, lane: true }), variants: 6 },
      { id: "L9", name: "Dumpling stall", note: "A one-room snack bar open over its counter, steamer baskets stacked on it, a corrugated roof and stools outside.", make: building(5, 8, 1, R, { style: "lane-stall", wealth: 0.2, lane: true }), variants: 6 },
      { id: "L10", name: "Lane café", note: "The same room in a rich quarter: folding glass doors drawn back, a timber counter and bench, a planter.", make: building(5, 8, 1, R, { style: "lane-stall", wealth: 0.9, lane: true }), variants: 6 },
    ],
  },
  {
    key: "offices",
    title: "Offices",
    blurb: "From curtain-wall boxes to Art Deco setbacks, Brutalist concrete and crowned towers.",
    models: [
      { id: "O1", name: "Glass office, four storeys", note: "", make: building(20, 16, 4, O, { style: "glass-box" }), variants: 4 },
      { id: "O2", name: "Glass office over shops", note: "Shop front on the ground floor.", make: building(24, 18, 6, [0, 0.25, 0.75, 0, 0], { style: "glass-box" }), variants: 4 },
      { id: "O3", name: "Art Deco tower", note: "1920s New York: limestone set back in tiers, strong vertical piers, a grand entrance.", make: building(24, 24, 10, O, { style: "art-deco" }), variants: 4 },
      { id: "O4", name: "Art Deco skyscraper", note: "Three setbacks, a stepped crown and a steel spire.", make: building(32, 32, 26, O, { style: "art-deco" }), variants: 4 },
      { id: "O5", name: "Brutalist block", note: "1960s concrete: deep-set windows, upper floors cantilevered over a recessed glass base, fins.", make: building(30, 20, 6, O, { style: "brutalist" }), variants: 3 },
      { id: "O6", name: "Crowned glass tower", note: "1980s postmodern: glass tower on a podium with a pyramid crown and a mast.", make: building(32, 32, 24, O, { style: "crown-tower" }), variants: 4 },
    ],
  },
  {
    key: "workshops",
    title: "Workshops",
    blurb: "Sheds, hangars and mills for light industry.",
    models: [
      { id: "W1", name: "Sawtooth workshop", note: "Corrugated walls, a sawtooth roof glazed toward the street.", make: building(16, 16, 1, W, { style: "sawtooth" }), variants: 5 },
      { id: "W2", name: "Sawtooth warehouse", note: "40 m square; three in ten get a chimney.", make: building(40, 40, 2, W, { style: "sawtooth" }), variants: 5 },
      { id: "W3", name: "Barrel-vault hangar", note: "A curved corrugated roof on low walls, its arched end to the street with big doors.", make: building(24, 36, 1, W, { style: "hangar" }), variants: 4 },
      { id: "W4", name: "Brick mill", note: "Victorian mill: tall brick storeys, a glazed monitor along the ridge and a tall chimney.", make: building(36, 16, 2, W, { style: "mill" }), variants: 3 },
    ],
  },
  {
    key: "civic",
    title: "Civic",
    blurb: "Halls, libraries and town halls, meant to stand out from everything around them.",
    models: [
      { id: "C1", name: "Copper-roofed hall", note: "Pale stone, tall storeys, a green copper hipped roof.", make: building(30, 24, 2, C, { style: "copper-roof" }), variants: 1 },
      { id: "C2", name: "Classical temple front", note: "Greek Revival: columns and a pediment on a flight of steps before a stone hall.", make: building(30, 30, 2, C, { style: "temple-front" }), variants: 3 },
      { id: "C3", name: "Domed hall", note: "Capitol style: a stone block with a drum, dome and lantern.", make: building(36, 30, 2, C, { style: "domed-hall" }), variants: 3 },
      { id: "C4", name: "Contemporary civic", note: "A glass hall under a solid volume that cantilevers over the entrance.", make: building(36, 24, 2, C, { style: "contemporary-civic" }), variants: 4 },
    ],
  },
  {
    key: "public",
    title: "Public buildings",
    blurb: "What the player builds with the School, Library and Clinic tools: one model each, on a 14 m by 28 m lot, the building over 60% of it and a yard behind.",
    models: [
      { id: "P1", name: "School", note: "Red brick under a slate roof, a white bell cupola with a clock, a flagpole, and a fenced playground with a court behind.", make: building(14, 28, 2, C, { fill: 0.6, public: 2 }), variants: 3 },
      { id: "P2", name: "Library", note: "One tall storey of pale stone, a columned porch on steps, a glass skylight on the roof and a hedged reading garden behind.", make: building(14, 28, 2, C, { fill: 0.6, public: 3 }), variants: 3 },
      { id: "P3", name: "Clinic", note: "White walls over a glazed ground floor, a coloured band, a canopied entrance under a lit green cross, and an ambulance bay behind.", make: building(14, 28, 3, C, { fill: 0.6, public: 4 }), variants: 3 },
      { id: "P4", name: "School on a wide lot", note: "The same school on a 24 m lot: the court and climbing frame side by side.", make: building(24, 28, 2, C, { fill: 0.6, public: 2 }), variants: 1 },
    ],
  },
  {
    key: "construction",
    title: "Construction",
    blurb: "A bare site, then the building rising inside green-netted scaffolding with a concrete slab at the working floor. Four storeys and up get a tower crane.",
    models: [
      { id: "K1", name: "Flats going up", note: "Drag the slider to raise it.", make: site(20, 14, 6, H), variants: 6, progress: 0.45 },
      { id: "K2", name: "House going up", note: "No crane under four storeys.", make: site(16, 28, 2, H, 80 / (16 * 28)), variants: 6, progress: 0.6 },
      { id: "K3", name: "Bare site", note: "Work has not started.", make: site(20, 14, 6, H), variants: 1, progress: 0 },
    ],
  },
  {
    key: "vehicles",
    title: "Vehicles",
    blurb: `Life size, to the same scale as buildings and streets. In the city view they grow up to ${VEHICLE_MAX_SCALE} times life size only when the camera is over ${VEHICLE_LIFE_WITHIN_M} m away, so they still show from a city-wide view. Transit vehicles are one box stretched to each kind's size.`,
    models: [
      {
        id: "V1",
        name: "Car",
        note: "4.5 m long. Paint is picked per car, weighted toward white, black and grey.",
        make: (v) => tinted(carGeometry(), PAINT[v % PAINT.length]),
        variants: PAINT.length,
      },
      { id: "V2", name: "Bus", note: `${TRANSIT[0].size[0]} m long.`, make: transit(0), variants: 1 },
      { id: "V3", name: "Tram", note: `${TRANSIT[1].size[0]} m long.`, make: transit(1), variants: 1 },
      { id: "V4", name: "Metro train", note: `${TRANSIT[2].size[0]} m long.`, make: transit(2), variants: 1 },
      { id: "V5", name: "Rail train", note: `${TRANSIT[3].size[0]} m long.`, make: transit(3), variants: 1 },
    ],
  },
  {
    key: "transit",
    title: "Transit stations and stops",
    blurb: "Every line starts at a station of its kind; its other stops get a shelter, platform or entrance. Shown on a local street in a line colour (switch colours with the variants). Vehicles lay over at a station behind its first stop.",
    models: [
      { id: "T1", name: "Bus station", note: "Three bus bays along the kerb under a long canopy, a glazed waiting hall, a departure board and a sign pylon.", make: onStreet(busStation, 0), variants: ACCENTS.length },
      { id: "T2", name: "Tram station", note: "A 40 m platform at tram-floor height under a glass canopy with wind screens, a siding behind for waiting trams, and a brick waiting room.", make: onStreet(tramStation, 1, true), variants: ACCENTS.length },
      { id: "T3", name: "Subway station", note: "A glass ticket hall on a small plaza, stairs down under a glass canopy, the metro sign cube, and a ventilation kiosk.", make: onStreet(subwayStation), variants: ACCENTS.length },
      { id: "T4", name: "Bus stop", note: "A sign pole and a glass shelter with a bench on the sidewalk.", make: onStreet(busStop), variants: ACCENTS.length },
      { id: "T5", name: "Tram stop", note: "A raised platform for one tram with a shelter.", make: onStreet(tramStop, undefined, true), variants: ACCENTS.length },
      { id: "T6", name: "Metro stop", note: "Every metro stop is a subway station; along a line it shows as a stair entrance on the sidewalk.", make: onStreet(metroStop), variants: ACCENTS.length },
      { id: "T7", name: "Tram track", note: "Two tracks set in the street, one each way, 3 m either side of the centre line, at standard gauge (1.435 m).", make: onStreet(() => new MeshBuilderEmpty().geometry(), undefined, true), variants: 1 },
    ],
  },
  {
    key: "people",
    title: "People",
    blurb: `Life size: 1.75 m tall, about half a storey. In the city view they grow up to ${PERSON_MAX_SCALE} times life size only when the camera is over ${PERSON_LIFE_WITHIN_M} m away. Each person keeps one top colour all day.`,
    models: [
      { id: "P1", name: "Walker", note: "1.75 m tall.", make: (v) => tinted(personGeometry(false), CLOTHES[v % CLOTHES.length]), variants: CLOTHES.length },
      { id: "P2", name: "Cyclist", note: "Seated on a bicycle.", make: (v) => tinted(personGeometry(true), CLOTHES[v % CLOTHES.length]), variants: CLOTHES.length },
      {
        id: "P3",
        name: "Scale check: high street",
        note: "Flats over shops on a local street, with walkers under the awnings, a cyclist, a car and a bus, placed as the city view places them.",
        make: streetScene,
        variants: 6,
      },
    ],
  },
];

const ALL = CATEGORIES.flatMap((c) => c.models);

// ---- Rendering ---------------------------------------------------------

/** A small stage: lights, a ground square and a camera framing one model. */
class Stage {
  readonly scene = new THREE.Scene();
  readonly camera = new THREE.PerspectiveCamera(35, 4 / 3, 0.1, 5000);
  private sun = new THREE.DirectionalLight(0xfff4e0, 2.2);
  private ground?: THREE.Mesh;
  built?: Built;

  constructor() {
    this.scene.background = new THREE.Color(0xdfe5e8);
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0x8d8a7a, 1.6));
    this.sun.castShadow = true;
    this.sun.shadow.mapSize.set(2048, 2048);
    this.scene.add(this.sun, this.sun.target);
  }

  show(model: Model, v: number, p: number): THREE.Box3 {
    this.clear();
    const b = (this.built = model.make(v, p ?? 1));
    this.scene.add(b.object);
    this.ground = groundSquare(b.pad, b.ground);
    this.scene.add(this.ground);
    const box = new THREE.Box3().setFromObject(b.object);
    // Shadows sized to the model.
    const r = box.getBoundingSphere(new THREE.Sphere()).radius + b.pad;
    const c = box.getCenter(new THREE.Vector3());
    this.sun.position.set(c.x - r, c.y + 2 * r, c.z + r * 0.8);
    this.sun.target.position.copy(c);
    const s = this.sun.shadow.camera;
    s.left = s.bottom = -r * 1.5;
    s.right = s.top = r * 1.5;
    s.near = 0.1;
    s.far = r * 6;
    s.updateProjectionMatrix();
    return box;
  }

  /** Points the camera at `box` from the front-right, above. */
  frame(box: THREE.Box3, aspect: number, target?: THREE.Vector3) {
    const c = box.getCenter(new THREE.Vector3());
    const r = box.getBoundingSphere(new THREE.Sphere()).radius;
    this.camera.aspect = aspect;
    const fov = THREE.MathUtils.degToRad(this.camera.fov);
    const fit = Math.min(fov, 2 * Math.atan(Math.tan(fov / 2) * aspect));
    const dist = (r / Math.sin(fit / 2)) * 1.02;
    const dir = new THREE.Vector3(0.75, 0.55, 1).normalize();
    this.camera.position.copy(c).addScaledVector(dir, dist);
    this.camera.near = dist / 100;
    this.camera.far = dist * 10;
    this.camera.lookAt(c);
    this.camera.updateProjectionMatrix();
    target?.copy(c);
  }

  clear() {
    if (this.built) {
      this.scene.remove(this.built.object);
      this.built.dispose();
      this.built = undefined;
    }
    if (this.ground) {
      this.scene.remove(this.ground);
      this.ground.geometry.dispose();
      this.ground = undefined;
    }
  }
}

const groundMat = new THREE.MeshLambertMaterial({ color: 0xb9c2b0 });

/** The ground under a model: a square `pad` m from the centre, following `ground`. */
function groundSquare(pad: number, ground?: Ground): THREE.Mesh {
  const geo = new THREE.PlaneGeometry(pad * 2, pad * 2, 24, 24).rotateX(-Math.PI / 2);
  const pos = geo.getAttribute("position") as THREE.BufferAttribute;
  for (let i = 0; i < pos.count; i++) {
    const [x, z] = [pos.getX(i), pos.getZ(i)];
    pos.setY(i, (ground ? ground(x, -z) : 0) - 0.05);
  }
  geo.computeVertexNormals();
  const mesh = new THREE.Mesh(geo, groundMat);
  mesh.receiveShadow = true;
  return mesh;
}

/** One renderer draws every thumbnail, then copies it onto the card's canvas. */
const THUMB_W = 480;
const THUMB_H = 360;
const thumbRenderer = new THREE.WebGLRenderer({ antialias: true });
thumbRenderer.setSize(THUMB_W, THUMB_H, false);
thumbRenderer.shadowMap.enabled = true;
thumbRenderer.localClippingEnabled = true;
const thumbStage = new Stage();

function drawThumb(model: Model, canvas: HTMLCanvasElement) {
  const box = thumbStage.show(model, 0, model.progress ?? 1);
  thumbStage.frame(box, THUMB_W / THUMB_H);
  thumbRenderer.render(thumbStage.scene, thumbStage.camera);
  canvas.width = THUMB_W;
  canvas.height = THUMB_H;
  canvas.getContext("2d")!.drawImage(thumbRenderer.domElement, 0, 0);
  thumbStage.clear();
}

// ---- Page --------------------------------------------------------------

const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

const hex = (c: THREE.Color) => `#${c.getHexString()}`;

function swatches(colors: THREE.Color[]) {
  return colors.map((c) => `<i style="background:${hex(c)}" title="${hex(c)}"></i>`).join("");
}

const nav = document.getElementById("nav")!;
nav.innerHTML = CATEGORIES.map((c) => `<a href="#${c.key}">${esc(c.title)}</a>`).join("") + `<a href="#colours">Colours</a>`;

const main = document.getElementById("models")!;
main.innerHTML =
  CATEGORIES.map(
    (c) => `<section id="${c.key}">
  <h2>${esc(c.title)}</h2>
  <p class="blurb">${esc(c.blurb)}</p>
  <div class="grid">${c.models
    .map(
      (m) => `<button class="card" id="${m.id.toLowerCase()}" data-id="${m.id}">
      <canvas width="4" height="3" aria-hidden="true"></canvas>
      <span class="label"><b>${m.id}</b> ${esc(m.name)}</span>
      ${m.note ? `<span class="note">${esc(m.note)}</span>` : ""}
      ${m.variants > 1 ? `<span class="note">${m.variants} colour variants</span>` : ""}
    </button>`,
    )
    .join("")}</div>
</section>`,
  ).join("") +
  `<section id="colours">
  <h2>Colours</h2>
  <p class="blurb">Every colour list the models pick from. Hover a swatch for its hex value.</p>
  <dl class="palettes">${[
    ...Object.entries(PALETTES),
    ["Car paint", PAINT] as const,
    ["Clothes", CLOTHES] as const,
    ["Transit liveries (bus, tram, metro, rail)", TRANSIT.map((t) => new THREE.Color(t.color))] as const,
  ]
    .map(([name, cs]) => `<dt>${esc(name)}</dt><dd>${swatches(cs)}</dd>`)
    .join("")}</dl>
</section>`;

// Draw thumbnails as their cards scroll into view, a few per frame.
const queue: HTMLElement[] = [];
const seen = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      seen.unobserve(e.target);
      queue.push(e.target as HTMLElement);
    }
  },
  { rootMargin: "300px" },
);
for (const card of main.querySelectorAll<HTMLElement>(".card")) seen.observe(card);
function drain() {
  const t0 = performance.now();
  while (queue.length && performance.now() - t0 < 30) {
    const card = queue.shift()!;
    const model = ALL.find((m) => m.id === card.dataset.id)!;
    drawThumb(model, card.querySelector("canvas")!);
    card.classList.add("drawn");
  }
  requestAnimationFrame(drain);
}
requestAnimationFrame(drain);

// ---- Close-up viewer -----------------------------------------------------

const dialog = document.getElementById("viewer") as HTMLDialogElement;
const canvas = dialog.querySelector("canvas")!;
const title = document.getElementById("v-title")!;
const note = document.getElementById("v-note")!;
const variantBox = document.getElementById("v-variants")!;
const variantLabel = document.getElementById("v-variant")!;
const progressBox = document.getElementById("v-progress-box")!;
const progress = document.getElementById("v-progress") as HTMLInputElement;
const renderer = new THREE.WebGLRenderer({ canvas, antialias: true });
renderer.setPixelRatio(Math.min(2, window.devicePixelRatio));
renderer.shadowMap.enabled = true;
renderer.localClippingEnabled = true;
const stage = new Stage();
// A mouse drag stops when its button is released; touch keeps a short glide.
canvas.addEventListener("pointerdown", (e) => (controls.enableDamping = e.pointerType === "touch"));
const controls = new OrbitControls(stage.camera, canvas);
controls.maxPolarAngle = Math.PI * 0.49;
controls.autoRotate = !matchMedia("(prefers-reduced-motion: reduce)").matches;
controls.autoRotateSpeed = 1.2;
controls.addEventListener("start", () => (controls.autoRotate = false));

let current: Model | undefined;
let variant = 0;
let reframe = true;

function render() {
  if (!current) return;
  const box = stage.show(current, variant, current.progress === undefined ? 1 : Number(progress.value));
  if (reframe) {
    // A site's box already holds the whole building (clipping hides what is
    // not built yet), so the view holds still while it rises.
    resize();
    stage.frame(box, canvas.clientWidth / Math.max(1, canvas.clientHeight), controls.target);
    reframe = false;
  }
  variantLabel.textContent = `Variant ${variant + 1} of ${current.variants}`;
}

function resize() {
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  if (canvas.width !== Math.round(w * renderer.getPixelRatio()) || canvas.height !== Math.round(h * renderer.getPixelRatio())) {
    renderer.setSize(w, h, false);
    stage.camera.aspect = w / Math.max(1, h);
    stage.camera.updateProjectionMatrix();
  }
}

function open(id: string) {
  const model = ALL.find((m) => m.id.toLowerCase() === id.toLowerCase());
  if (!model) return;
  current = model;
  variant = 0;
  reframe = true;
  title.textContent = `${model.id} ${model.name}`;
  note.textContent = model.note;
  variantBox.hidden = model.variants < 2;
  progressBox.hidden = model.progress === undefined;
  progress.value = String(model.progress ?? 1);
  if (!dialog.open) dialog.showModal();
  controls.autoRotate = !matchMedia("(prefers-reduced-motion: reduce)").matches;
  render();
  renderer.setAnimationLoop(() => {
    resize();
    controls.update();
    renderer.render(stage.scene, stage.camera);
  });
}

function close() {
  renderer.setAnimationLoop(null);
  stage.clear();
  current = undefined;
  if (dialog.open) dialog.close();
}

main.addEventListener("click", (e) => {
  const card = (e.target as HTMLElement).closest<HTMLElement>(".card");
  if (card) {
    history.replaceState(null, "", `#${card.id}`);
    open(card.dataset.id!);
  }
});
document.getElementById("v-close")!.addEventListener("click", () => close());
dialog.addEventListener("close", () => close());
const step = (d: number) => {
  if (!current) return;
  variant = (variant + d + current.variants) % current.variants;
  render();
};
document.getElementById("v-prev")!.addEventListener("click", () => step(-1));
document.getElementById("v-next")!.addEventListener("click", () => step(1));
progress.addEventListener("input", () => stage.built?.progress?.(Number(progress.value)));
dialog.addEventListener("keydown", (e) => {
  if (e.key === "ArrowLeft") step(-1);
  if (e.key === "ArrowRight") step(1);
});

// #h3 opens that model directly.
const fromHash = () => {
  const id = location.hash.slice(1);
  if (ALL.some((m) => m.id.toLowerCase() === id.toLowerCase())) open(id);
};
window.addEventListener("hashchange", fromHash);
fromHash();

// Exposed so a headless check can render every model.
(window as unknown as { gallery: object }).gallery = { ids: ALL.map((m) => m.id), open, close };
