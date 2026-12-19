// Buildings drawn so their use is plain to see. Each building takes a
// form from its main use and how many homes it holds (house, row of
// houses, flats, shop, office, workshop, civic; the city's schools,
// libraries and clinics have forms of their own), then one of that form's
// styles after real architecture (see STYLES and styles.ts), picked from
// its lot. A home or office over shops gets a shop front on its ground
// floor.
//
// Each building stands on its lot: its front wall on the lot's front line,
// right behind the sidewalk, as wide as the lot, so neighbours stand wall
// to wall along the street. Detached houses stand back behind a yard.
// Draws the records it is given; no rules here.
import * as THREE from "three";
import { MeshBuilder, hash01, pick, type V3 } from "./mesh";
import { glowAtNight, type WindowMode } from "./night";
import {
  AWNING, BAY, CHIMNEY, CIVIC_WALL, COPPER, DOOR, DRIVE, ENTRANCE, FACADES, FLAT_ROOFS, FLAT_WALL, Frame, GARAGE_DOOR, GLAZING, HEDGE,
  HOUSE_ROOF, HOUSE_WALL, LAWN, OFFICE_WALL, PAVING, PLINTH, SHED_ROOF, SHED_WALL, SHOP_STOREY_M, SHOP_WALL, STOREY_M,
  door, flatRoof, gable, hipRoof, patch, roofUnits, type Facade, type Lot, type Parts,
} from "./kit";
import * as S from "./styles";
import * as Lanes from "./lanes";
import * as Publics from "./publics";
import * as Roadside from "./roadside";

/**
 * Floats per building record: lot front edge x0, y0, x1, y1 (metres), lot
 * depth, footprint m², floors, floor m² per use (5), the day it went up,
 * how well off its neighbourhood is (0..1), 1 if it stands on a lane
 * no van can reach (an alley), and which of the city's buildings it is
 * (0 none, 2 school, 3 library, 4 clinic, 5 high school, 6 college, as `Sim.public_at` numbers them),
 * the hour of that day construction started and how many hours it takes,
 * and how many car spaces it provides.
 */
export const STRIDE = 19;
/** Index of the day construction started, within its record. */
export const BUILT_DAY = 12;
/** Index of the hour of `BUILT_DAY` construction started (0, 0: finished from the start of that day). */
export const START_H = 16;
/** Index of how many hours construction takes. */
export const BUILD_H = 17;
/** Index of the neighbourhood's wealth, 0..1, within a record. */
export const WEALTH = 13;
/** Index of the lane flag within a record. */
export const LANE = 14;
/** Index of the public kind within a record. */
export const PUBLIC = 15;
/** Index of the car spaces within a record. */
export const PARKING = 18;
const HOUSING = 0;
const RETAIL = 1;
const OFFICE = 2;
const WORKSHOP = 3;
const CIVIC = 4;

/** Shopfronts narrower than this (m) are small lane bars and eateries. */
const NARROW_SHOP_M = 9;

/** Floor m² of one home, as the simulation counts them (land::Use::Housing). */
const HOME_M2 = 75;

/** Every colour list buildings pick from, by what it colours. */
export const PALETTES: Record<string, THREE.Color[]> = {
  "House walls": HOUSE_WALL,
  "House roofs": HOUSE_ROOF,
  "Flat walls": FLAT_WALL,
  "Shop walls": SHOP_WALL,
  Awnings: AWNING,
  "Office walls": OFFICE_WALL,
  "Workshop walls": SHED_WALL,
  "Flat roofs": FLAT_ROOFS,
  "Civic walls and copper": [CIVIC_WALL, COPPER],
  "Front doors": DOOR,
  Lawns: LAWN,
  ...S.STYLE_PALETTES,
  ...Lanes.LANE_PALETTES,
};

/** The shape a building takes, from its main use and how many homes it holds. */
export type Form = "house" | "row" | "flats" | "shop" | "office" | "workshop" | "civic" | "school" | "library" | "clinic";

/** A way of drawing one form, after a real architectural style. */
export interface Style {
  id: string;
  name: string;
  form: Form;
  /** Whether it suits a building this many floors high and this wide (default: always). */
  fits?: (floors: number, w: number) => boolean;
  /**
   * Lanes (alleys): "only" styles are drawn on lane lots alone, and a lane
   * lot picks among "only" and "also" styles when one fits.
   */
  lane?: "only" | "also";
  /**
   * Roadside styles, drawn on single-storey shop lots alone where the shop
   * keeps a car park in front; such a lot always takes one of them.
   */
  car?: boolean;
  /** How often it is picked among the styles that fit, relative to others (default 1). */
  weight?: number;
  build: (L: Lot) => void;
}

/**
 * Every style, by form. A building gets one of the styles of its form
 * that fit it, picked from its lot so it never changes.
 */
export const STYLES: Style[] = [
  { id: "cottage", name: "Cottage", form: "house", build: (L) => detached(L.parts, L.f, L.w, L.lotDepth, L.footprint, L.floors, L.t) },
  { id: "craftsman", name: "Craftsman bungalow", form: "house", build: S.craftsman },
  { id: "modern-house", name: "Modern house", form: "house", build: S.modernHouse },
  { id: "terrace", name: "Terraced houses", form: "row", build: (L) => townhouse(L.parts, L.f, L.w, L.d, L.floors, L.row, L.t) },
  { id: "brownstone", name: "Brownstones", form: "row", fits: (n, w) => n >= 2 && w >= 5, build: S.brownstone },
  { id: "canal-house", name: "Canal houses", form: "row", fits: (n) => n >= 2, build: S.canalHouse },
  { id: "block", name: "Balcony block", form: "flats", build: (L) => flats(L.parts, L.f, L.w, L.d, L.floors, L.shopsBelow, L.t) },
  { id: "haussmann", name: "Haussmann block", form: "flats", fits: (n) => n >= 4 && n <= 9, build: S.haussmann },
  { id: "modernist", name: "Modernist slab", form: "flats", fits: (n, w) => n >= 4 && n <= 16 && w >= 12, build: S.modernist },
  { id: "res-tower", name: "Residential tower", form: "flats", fits: (n, w) => n >= 10 && w >= 16, build: S.residentialTower },
  // Narrow shopfronts (the small lots along alleys) are lane bars and eateries.
  { id: "high-street", name: "High-street shop", form: "shop", fits: (n, w) => n > 3 || w >= NARROW_SHOP_M, build: (L) => shop(L.parts, L.f, L.w, L.d, L.floors, L.t) },
  { id: "false-front", name: "Main-street false front", form: "shop", fits: (n, w) => n <= 3 && w >= NARROW_SHOP_M, build: S.falseFront },
  { id: "pavilion", name: "Glass pavilion", form: "shop", fits: (n, w) => n === 1 && w >= NARROW_SHOP_M, build: S.pavilion },
  { id: "izakaya", name: "Yokocho izakaya", form: "shop", lane: "also", fits: (n, w) => n <= 3 && w < NARROW_SHOP_M, build: S.izakaya },
  // Lanes: small buildings packed along alleys, after Beijing's hutongs
  // and Seoul's alley quarters, plainer or smarter with the neighbourhood.
  { id: "courtyard", name: "Lane courtyard house", form: "row", lane: "only", fits: (n) => n <= 2, build: Lanes.courtyardHouse },
  { id: "courtyard", name: "Lane courtyard house", form: "flats", lane: "only", fits: (n) => n <= 2, build: Lanes.courtyardHouse },
  { id: "lane-house", name: "Lane walk-up", form: "row", lane: "only", fits: (n) => n >= 2 && n <= 5, build: Lanes.laneHouse },
  { id: "lane-house", name: "Lane walk-up", form: "flats", lane: "only", fits: (n) => n >= 2 && n <= 5, build: Lanes.laneHouse },
  { id: "shophouse", name: "Lane shophouse", form: "flats", lane: "only", fits: (n) => n >= 2 && n <= 5, build: Lanes.shophouse },
  { id: "shophouse", name: "Lane shophouse", form: "shop", lane: "only", fits: (n) => n >= 2 && n <= 5, build: Lanes.shophouse },
  { id: "lane-stall", name: "Lane eatery", form: "shop", lane: "only", fits: (n) => n === 1, build: Lanes.laneStall },
  // Roadside shops behind their car parks, after small-town America.
  { id: "strip-shops", name: "Strip shops", form: "shop", car: true, weight: 3, build: Roadside.stripShops },
  { id: "gas-station", name: "Gas station", form: "shop", car: true, fits: (_n, w) => w >= 12, build: Roadside.gasStation },
  { id: "diner", name: "Roadside diner", form: "shop", car: true, fits: (_n, w) => w >= 10, build: Roadside.diner },
  { id: "glass-box", name: "Glass office", form: "office", build: (L) => glassOffice(L) },
  { id: "art-deco", name: "Art Deco tower", form: "office", fits: (n) => n >= 6, build: S.artDeco },
  { id: "brutalist", name: "Brutalist block", form: "office", fits: (n, w) => n >= 3 && n <= 14 && w >= 12, build: S.brutalist },
  { id: "crown-tower", name: "Crowned glass tower", form: "office", fits: (n, w) => n >= 12 && w >= 16, build: S.crownTower },
  { id: "sawtooth", name: "Sawtooth workshop", form: "workshop", build: (L) => workshop(L.parts, L.f, L.w, L.d, L.floors, L.t) },
  { id: "hangar", name: "Barrel-vault hangar", form: "workshop", fits: (n, w) => n <= 2 && w >= 12, build: S.hangar },
  { id: "mill", name: "Brick mill", form: "workshop", build: S.mill },
  { id: "copper-roof", name: "Copper-roofed hall", form: "civic", build: (L) => civic(L.parts, L.f, L.w, L.d, L.floors) },
  { id: "temple-front", name: "Classical temple front", form: "civic", fits: (_n, w) => w >= 16, build: S.templeFront },
  { id: "domed-hall", name: "Domed hall", form: "civic", fits: (_n, w) => w >= 16, build: S.domedHall },
  { id: "contemporary-civic", name: "Contemporary civic", form: "civic", fits: (_n, w) => w >= 16, build: S.contemporaryCivic },
  // The city's own buildings, one model each, so each reads at a glance.
  { id: "school", name: "School", form: "school", build: Publics.school },
  { id: "library", name: "Library", form: "library", build: Publics.library },
  { id: "clinic", name: "Clinic", form: "clinic", build: Publics.clinic },
];

/** The form of each of the city's own buildings, by public kind. */
// A high school is a bigger school; a college a stately civic hall.
const PUBLIC_FORMS: Record<number, Form> = {
  [Publics.SCHOOL]: "school",
  [Publics.LIBRARY]: "library",
  [Publics.CLINIC]: "clinic",
  [Publics.HIGH_SCHOOL]: "school",
  [Publics.COLLEGE]: "civic",
};

/** The style for a building of `form`: `forced` if it names one of that form, else one picked from the lot. */
function styleFor(form: Form, L: Lot, forced?: string): Style {
  const own = STYLES.filter((s) => s.form === form);
  const chosen = forced && own.find((s) => s.id === forced);
  if (chosen) return chosen;
  const fit = own.filter((s) => !s.fits || s.fits(L.floors, L.w / Math.max(1, form === "row" ? L.row : 1)));
  // A lane lot takes a lane style where one fits, and a shop with a car
  // park in front a roadside one; other lots never do.
  const lane = L.lane ? fit.filter((s) => s.lane) : [];
  const roadside = carLot(form, L) ? fit.filter((s) => s.car) : [];
  const street = fit.filter((s) => s.lane !== "only" && !s.car);
  const choice = lane.length ? lane : roadside.length ? roadside : street.length ? street : own.filter((s) => s.lane !== "only" && !s.car);
  const weighted = (choice.length ? choice : own).flatMap((s) => Array<Style>(s.weight ?? 1).fill(s));
  return pick(weighted, hash01(L.t, 77));
}

/**
 * Whether a building of `form` keeps a car park in front: a single-storey
 * shop off the lanes that provides car spaces, on a lot with room for a
 * row of them in front.
 */
function carLot(form: Form, L: Pick<Lot, "floors" | "lane" | "parking" | "lotDepth" | "d">): boolean {
  return form === "shop" && L.floors === 1 && !L.lane && L.parking > 0 && L.lotDepth - L.d >= Roadside.CAR_PARK_MIN_M;
}

/**
 * Builds every building into a few merged meshes, one per facade texture.
 * `toScene` maps simulation metres to scene x/z.
 */
export function buildBuildings(
  records: Float32Array,
  toScene: (x: number, y: number) => [number, number],
  ground: (x: number, y: number) => number = () => 0,
  style?: string,
): THREE.Group {
  const parts = Object.fromEntries(FACADES.map((k) => [k, new MeshBuilder()])) as Parts;
  const count = Math.floor(records.length / STRIDE);
  for (let i = 0; i < count; i++) {
    const r = i * STRIDE;
    const [x0, y0, x1, y1, lotDepth, footprint] = records.subarray(r, r + 6);
    const width = Math.hypot(x1 - x0, y1 - y0);
    if (width < 1 || lotDepth < 1) continue;
    // Along the street, and back from it (left of the front edge), in
    // simulation metres; then both into the scene.
    const [ux, uy] = [(x1 - x0) / width, (y1 - y0) / width];
    const [vx, vy] = [-uy, ux];
    const [ox, oz] = toScene(x0, y0);
    const [ax, az] = toScene(x0 + ux, y0 + uy);
    const [bx, bz] = toScene(x0 + vx, y0 + vy);
    const f = new Frame(ox, oz, ax - ox, az - oz, bx - ox, bz - oz);
    const depth = Math.min(lotDepth, Math.max(6, footprint / width));
    const floors = Math.max(1, Math.round(records[r + 6]));
    const uses = Array.from(records.subarray(r + 7, r + 12));
    // On a slope the ground floor is at street level, at the front door;
    // where the ground falls away behind, a stone plinth carries it.
    const at = (u: number, v: number) => ground(x0 + ux * u + vx * v, y0 + uy * u + vy * v);
    const base = at(width / 2, 0);
    const foot = Math.min(at(0, 0), at(width, 0), at(0, depth), at(width, depth));
    // Who uses it, for which windows are lit after dark.
    const used = uses.reduce((a, b) => a + b, 0) || 1;
    const win: V3 = [uses[HOUSING] / used, uses[RETAIL] / used, hash01(x0, y0, 11)];
    for (const b of Object.values(parts)) {
      b.lift = base;
      b.win = win;
    }
    if (base - foot > 0.3) f.walls(parts.plain, 0, 0, width, depth, foot - base - 0.5, 0, PLINTH);
    const wealth = records[r + WEALTH];
    const lane = records[r + LANE] === 1;
    const parking = records[r + PARKING];
    building(parts, f, width, depth, floors, uses, hash01(x0, y0), lotDepth, footprint, wealth, lane, parking, style, PUBLIC_FORMS[records[r + PUBLIC]]);
  }
  const group = new THREE.Group();
  for (const facade of Object.keys(parts) as Facade[]) {
    const b = parts[facade];
    if (b.vertexCount === 0) continue;
    const mesh = new THREE.Mesh(b.geometry(), material(facade));
    mesh.userData.facade = facade;
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    group.add(mesh);
  }
  return group;
}

function building(parts: Parts, f: Frame, w: number, d: number, floors: number, uses: number[], t: number, lotDepth: number, footprint: number, wealth: number, lane: boolean, parking: number, style?: string, own?: Form) {
  const total = uses.reduce((a, b) => a + b, 0) || 1;
  const main = uses.indexOf(Math.max(...uses));
  // Shops on the ground floor of a taller home or office building: at
  // least a fifth of a ground floor's space is retail.
  const shopsBelow = main !== RETAIL && floors >= 2 && uses[RETAIL] >= 0.2 * w * d && uses[RETAIL] / total < 0.6;
  // How homes are arranged follows how many there are: one or two make a
  // house, a few side by side a row with a door each, more a block of flats.
  const homes = uses[HOUSING] / HOME_M2;
  const row = Math.max(1, Math.min(Math.floor(w / 4.5), Math.round(homes)));
  const L: Lot = { parts, f, w, d, lotDepth, footprint, floors, t, shopsBelow, homes, row, wealth, lane, parking };
  let form: Form;
  if (own) {
    styleFor(own, L, style).build(L);
    return;
  }
  switch (main) {
    case HOUSING:
      if (!shopsBelow && floors <= 2 && homes <= 2.5 && w >= 10) form = "house";
      else if (!shopsBelow && floors <= 3 && homes / row <= 1.6) form = "row";
      else form = "flats";
      break;
    case RETAIL:
      form = "shop";
      break;
    case OFFICE:
      form = "office";
      break;
    case WORKSHOP:
      form = "workshop";
      break;
    case CIVIC:
    default:
      form = "civic";
  }
  styleFor(form, L, style).build(L);
}

/** A glass office: curtain walls, a flat roof with plant boxes. */
function glassOffice(L: Lot) {
  const { parts, f, w, d, floors, t, shopsBelow } = L;
  const wall = pick(OFFICE_WALL, hash01(t * 1000, 1));
  const base = shopsBelow ? shopFront(parts, f, w, d, t, wall) : 0;
  const top = base + (floors - (shopsBelow ? 1 : 0)) * STOREY_M;
  f.walls(parts.office, 0, 0, w, d, base, top, wall, BAY.office, STOREY_M);
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  roofUnits(parts.plain, f, w, d, top, hash01(t * 1000, 2));
}

/**
 * A detached house for one or two households, set back behind a front
 * yard: a main block with its ridge along the street, often a wing with a
 * gable to the street, a porch over the front door, a driveway down one
 * side and on some a garage.
 */
function detached(parts: Parts, frame: Frame, w: number, lotD: number, fp: number, floors: number, t: number) {
  const k = (n: number) => hash01(t * 1000, n);
  // Lay it out with the drive on the left, then mirror half of them.
  const f = k(1) < 0.5 ? frame : frame.mirrored(w);
  const m = 0.8;
  const drive = 3;
  const hu0 = m + drive + 0.4;
  const hw = Math.min(w - m - hu0, Math.max(6, Math.sqrt(fp * 1.4)));
  const hu1 = hu0 + hw;
  const hd = Math.min(Math.max(6, fp / hw), lotD * 0.5);
  const v0 = Math.min(7, Math.max(3, lotD - hd - 8)); // front yard depth
  const v1 = v0 + hd;
  const top = floors * STOREY_M;
  const wall = pick(HOUSE_WALL, k(2));
  const roof = pick(HOUSE_ROOF, k(3));

  // Ground: lawn, the drive and a path to the door.
  patch(parts, f, 0, 0, w, v1 + 2, 0.03, pick(LAWN, k(4)));
  const garage = k(5) < 0.55;
  patch(parts, f, m, 0, m + drive, v0 + (garage ? 0.5 : 6), 0.06, DRIVE);

  // Main block, ridge along the street.
  f.walls(parts.house, hu0, v0, hu1, v1, 0, top, wall, BAY.house, STOREY_M);
  const ridge = gable(parts, f, hu0, v0, hu1, v1, top, roof, wall, true);

  // A wing stepping forward on the far side, gable to the street.
  const wing = k(6) < 0.7 && hw >= 7.5;
  const ww = hw * (0.38 + 0.12 * k(7));
  if (wing) {
    const wtop = floors === 2 && k(8) < 0.4 ? STOREY_M : top;
    const wv0 = v0 - 1.8 - 1.2 * k(9);
    f.walls(parts.house, hu1 - ww, wv0, hu1, v0 + hd * 0.6, 0, wtop, wall, BAY.house, STOREY_M);
    gable(parts, f, hu1 - ww, wv0, hu1, v0 + hd * 0.6, wtop, roof, wall, false, 0.45);
  }

  // Front door under a porch roof, between the drive and the wing.
  const du = hu0 + ((wing ? hu1 - ww : hu1) - hu0) * (wing ? 0.5 : 0.3 + 0.4 * k(10));
  door(parts, f, du, v0, 1, 2.2, pick(DOOR, k(11)));
  f.face(parts.plain, [[du - 1.2, v0, 2.7], [du + 1.2, v0, 2.7], [du + 1.2, v0 - 1.5, 2.45], [du - 1.2, v0 - 1.5, 2.45]], roof, [0, -1, 1]);
  patch(parts, f, du - 0.6, 0, du + 0.6, v0 - 0.6, 0.06, PAVING);

  if (garage) {
    const gv1 = v0 + 6.5;
    f.walls(parts.plain, m, v0 + 0.5, m + drive + 0.3, gv1, 0, 3, wall);
    f.top(parts.plain, m - 0.2, v0 + 0.3, m + drive + 0.5, gv1, 3, flatRoof(t));
    f.face(parts.plain, [[m + 0.3, v0 + 0.44, 0.05], [m + drive - 0.1, v0 + 0.44, 0.05], [m + drive - 0.1, v0 + 0.44, 2.3], [m + 0.3, v0 + 0.44, 2.3]], GARAGE_DOOR, [0, -1, 0]);
  }
  // A hedge along the street on some, with a gap for the path.
  if (k(12) < 0.5) {
    f.box(parts.plain, m + drive + 0.3, 0.3, du - 0.8, 0.9, 0, 0.9, HEDGE);
    f.box(parts.plain, du + 0.8, 0.3, w - 0.3, 0.9, 0, 0.9, HEDGE);
  }
  if (k(13) < 0.4) f.box(parts.plain, hu0 + 0.8, v0 + hd * 0.6, hu0 + 1.6, v0 + hd * 0.6 + 0.8, top, ridge + 0.8, CHIMNEY);
}

/**
 * A row of `n` houses side by side filling the lot's width, each with its
 * own colours, roof and front door. Some turn a gable to the street.
 */
function townhouse(parts: Parts, f: Frame, w: number, d: number, floors: number, n: number, t: number) {
  const hw = w / n;
  for (let i = 0; i < n; i++) {
    const k = hash01(t * 1000, i);
    const u0 = i * hw;
    const u1 = u0 + hw;
    const top = Math.max(1, floors - (hash01(k, 3) < 0.2 ? 1 : 0)) * STOREY_M;
    const wall = pick(HOUSE_WALL, hash01(k, 1));
    const roof = pick(HOUSE_ROOF, hash01(k, 2));
    const hd = Math.min(d, 12);
    f.walls(parts.house, u0, 0, u1, hd, 0, top, wall, BAY.house, STOREY_M);
    const front = hw >= 6 && hash01(k, 6) < 0.3;
    const ridge = gable(parts, f, u0, 0, u1, hd, top, roof, wall, !front, front ? 0.5 : 0.35);
    // The door to one side, alternating along the row.
    const du = (i + hash01(k, 7)) % 2 < 1 ? u0 + Math.min(1.2, hw * 0.25) : u1 - Math.min(1.2, hw * 0.25);
    door(parts, f, du, 0, 1, 2.2, pick(DOOR, hash01(k, 4)));
    if (hash01(k, 5) < 0.4) f.box(parts.plain, u1 - 1.6, hd * 0.3, u1 - 0.8, hd * 0.3 + 0.8, top, ridge + 1, CHIMNEY);
  }
}

/**
 * A block of flats: balconied windows and a shared entrance. Up to three
 * storeys it has a hipped roof; taller, a flat roof with a cornice and
 * roof plant.
 */
function flats(parts: Parts, f: Frame, w: number, d: number, floors: number, shopsBelow: boolean, t: number) {
  const wall = pick(FLAT_WALL, hash01(t, 1));
  const base = shopsBelow ? shopFront(parts, f, w, d, t, wall) : 0;
  const top = base + (floors - (shopsBelow ? 1 : 0)) * STOREY_M;
  f.walls(parts.flat, 0, 0, w, d, base, top, wall, BAY.flat, STOREY_M);
  if (!shopsBelow) {
    const u = w * (0.3 + 0.4 * hash01(t, 7));
    door(parts, f, u, 0, 1.8, 2.6, ENTRANCE);
    f.box(parts.plain, u - 1.6, -1.4, u + 1.6, 0, 2.9, 3.1, wall.clone().multiplyScalar(0.8));
  }
  if (floors <= 3 && !shopsBelow) {
    hipRoof(parts.plain, f, w, d, top, Math.min(w, d) * 0.3, pick(HOUSE_ROOF, hash01(t, 8)));
    return;
  }
  f.top(parts.plain, 0, 0, w, d, top, flatRoof(t));
  // A cornice so the roofline reads.
  f.walls(parts.plain, -0.2, -0.3, w + 0.2, d, top, top + 0.6, wall.clone().multiplyScalar(0.85));
  roofUnits(parts.plain, f, w, d, top + 0.6, hash01(t, 2));
}

/** A shop or shopping hall: tall glass front, awning, flat roof. */
function shop(parts: Parts, f: Frame, w: number, d: number, floors: number, t: number) {
  const wall = pick(SHOP_WALL, hash01(t, 3));
  let roof = shopFront(parts, f, w, d, t, wall);
  if (floors > 1) {
    const top = roof + (floors - 1) * STOREY_M;
    f.walls(parts.flat, 0, 0, w, d, roof, top, wall, BAY.flat, STOREY_M);
    roof = top;
  }
  f.top(parts.plain, 0, 0, w, d, roof, flatRoof(t));
  f.walls(parts.plain, 0, 0, w, d, roof, roof + 1, wall);
  roofUnits(parts.plain, f, w, d, roof, hash01(t, 2));
}

/**
 * A ground floor with shop windows along the street, plain walls behind,
 * and an awning over the pavement. Returns the height of its top.
 */
function shopFront(parts: Parts, f: Frame, w: number, d: number, t: number, wall: THREE.Color): number {
  const top = SHOP_STOREY_M;
  f.walls(parts.flat, 0, 0, w, d, 0, top, wall, BAY.flat, SHOP_STOREY_M, parts.shop, pick(SHOP_WALL, hash01(t, 5)));
  const awning = pick(AWNING, hash01(t, 6));
  const inset = Math.min(0.6, w * 0.05);
  // A narrow shopfront (along an alley) keeps its awning short.
  const reach = w < NARROW_SHOP_M ? 0.8 : 1.6;
  f.face(parts.plain, [[inset, 0, 3.3], [w - inset, 0, 3.3], [w - inset, -reach, 3.3 - reach * 0.375], [inset, -reach, 3.3 - reach * 0.375]], awning, [0, -1, 1]);
  return top;
}

/** A workshop or warehouse: a tall shed with a sawtooth roof and glazing. */
function workshop(parts: Parts, f: Frame, w: number, d: number, floors: number, t: number) {
  const wall = pick(SHED_WALL, hash01(t, 1));
  const eave = Math.max(6, floors * 4);
  f.walls(parts.shed, 0, 0, w, d, 0, eave, wall, BAY.shed, eave);
  // Teeth run along the street; each rises toward the street with glazing
  // on its steep side.
  const teeth = Math.max(1, Math.round(d / 8));
  const step = d / teeth;
  const rise = 3;
  for (let i = 0; i < teeth; i++) {
    const [va, vb] = [i * step, (i + 1) * step];
    f.face(parts.plain, [[0, va, eave + rise], [w, va, eave + rise], [w, vb, eave], [0, vb, eave]], SHED_ROOF, [0, 1, 1]);
    f.face(parts.plain, [[0, va, eave], [w, va, eave], [w, va, eave + rise], [0, va, eave + rise]], GLAZING, [0, -1, 0]);
    f.face(parts.plain, [[0, va, eave], [0, vb, eave], [0, va, eave + rise]], wall, [-1, 0, 0]);
    f.face(parts.plain, [[w, va, eave], [w, vb, eave], [w, va, eave + rise]], wall, [1, 0, 0]);
  }
  if (hash01(t, 9) < 0.3) f.box(parts.plain, w - 3, d - 3, w - 1.6, d - 1.6, 0, eave + rise + 6, CHIMNEY);
}

/** A civic building: tall stone storeys and a green copper hipped roof. */
function civic(parts: Parts, f: Frame, w: number, d: number, floors: number) {
  const storey = STOREY_M * 1.3;
  const top = floors * storey;
  f.walls(parts.flat, 0, 0, w, d, 0, top, CIVIC_WALL, BAY.flat, storey);
  hipRoof(parts.plain, f, w, d, top, Math.min(w, d) * 0.35, COPPER);
}

const SCAFFOLD = new THREE.Color(0xb8bec4);
const NETTING = new THREE.Color(0x6f9a7a);
const CRANE = new THREE.Color(0xe0a91c);
const DIRT = new THREE.Color(0x9a8166);
const SLAB = new THREE.Color(0x8d8f91);

/**
 * A building going up: the finished building (cut off at `cut` as it
 * rises), scaffolding around it, a bare site under it and, on taller
 * buildings, a tower crane. Heights are scene y.
 */
export class Site {
  readonly group = new THREE.Group();
  /** Keeps what is below the plane's height: the building built so far. */
  private plane = new THREE.Plane(new THREE.Vector3(0, -1, 0), 0);
  private scaffold: THREE.Mesh;
  private slab: THREE.Mesh;
  private extras: THREE.Object3D[];
  private materials: THREE.Material[] = [];
  readonly base: number;
  readonly top: number;

  constructor(record: Float32Array, toScene: (x: number, y: number) => [number, number], ground: (x: number, y: number) => number) {
    const building = buildBuildings(record, toScene, ground);
    for (const m of building.children as THREE.Mesh[]) {
      const mat = (m.material as THREE.Material).clone();
      nightLights(mat, m.userData.facade);
      mat.clippingPlanes = [this.plane];
      mat.clipShadows = true;
      m.material = mat;
      this.materials.push(mat);
    }
    const [x0, y0, x1, y1, lotDepth, footprint] = record;
    const width = Math.max(1, Math.hypot(x1 - x0, y1 - y0));
    const [ux, uy] = [(x1 - x0) / width, (y1 - y0) / width];
    const [vx, vy] = [-uy, ux];
    const [ox, oz] = toScene(x0, y0);
    const [ax, az] = toScene(x0 + ux, y0 + uy);
    const [bx, bz] = toScene(x0 + vx, y0 + vy);
    const lotFrame = new Frame(ox, oz, ax - ox, az - oz, bx - ox, bz - oz);
    const depth = Math.min(lotDepth, Math.max(6, footprint / width));
    // A roadside shop stands at the back of its lot, behind its car park.
    const uses = Array.from(record.subarray(7, 12));
    const shop = uses.indexOf(Math.max(...uses)) === RETAIL && !record[PUBLIC];
    const roadside = shop && carLot("shop", { floors: Math.max(1, Math.round(record[6])), lane: record[LANE] === 1, parking: record[PARKING], lotDepth, d: depth });
    const f = roadside ? lotFrame.shifted(0, lotDepth - depth) : lotFrame;
    this.base = ground(x0 + ux * (width / 2), y0 + uy * (width / 2));
    this.top = new THREE.Box3().setFromObject(building).max.y;
    const floors = Math.max(1, Math.round(record[6]));

    // The bare lot, then scaffolding one unit high (stretched as it rises)
    // and a concrete slab marking the floor being built.
    const site = new MeshBuilder();
    site.lift = this.base + 0.08;
    lotFrame.top(site, 0, 0, width, lotDepth, 0, DIRT);
    if (floors >= 4) {
      // A tower crane at the back corner, its jib over the building.
      const h = this.top - this.base + 10;
      f.box(site, width - 1, depth + 1, width + 1, depth + 3, 0, h, CRANE);
      f.box(site, -width * 0.3, depth + 1.4, width + 6, depth + 2.6, h, h + 1.6, CRANE);
      f.box(site, width + 3, depth + 0.5, width + 6, depth + 3.5, h - 2, h, SLAB);
    }
    const lot = new THREE.Mesh(site.geometry(), new THREE.MeshLambertMaterial({ vertexColors: true }));
    lot.receiveShadow = lot.castShadow = true;

    const sc = new MeshBuilder();
    // One pole per 2.5 m bay; the texture stretches with the height.
    f.walls(sc, -1, -1, width + 1, depth + 1, 0, 1, SCAFFOLD, 2.5, 1);
    this.scaffold = new THREE.Mesh(sc.geometry(), scaffoldMaterial());
    this.scaffold.position.y = this.base;
    const sl = new MeshBuilder();
    f.top(sl, -0.4, -0.4, width + 0.4, depth + 0.4, 0, SLAB);
    this.slab = new THREE.Mesh(sl.geometry(), new THREE.MeshLambertMaterial({ vertexColors: true }));
    this.extras = [lot, this.scaffold, this.slab];
    this.group.add(building, ...this.extras);
    this.set(0);
  }

  /** Shows the building `progress` of the way up (0 bare site, 1 done). */
  set(progress: number) {
    const p = Math.min(1, Math.max(0, progress));
    const done = p >= 1;
    for (const o of this.extras) o.visible = !done;
    const cut = done ? Infinity : this.base + (this.top - this.base) * p;
    this.plane.constant = cut;
    // Scaffolding stays a storey ahead of the walls.
    const h = Math.max(0.01, Math.min(this.top + 1.5, cut + 2.5) - this.base);
    this.scaffold.scale.y = h;
    this.scaffold.visible = !done && p > 0;
    this.slab.position.y = cut + 0.05;
    this.slab.visible = !done && p > 0;
  }

  dispose() {
    this.group.traverse((o) => {
      if (o instanceof THREE.Mesh) o.geometry.dispose();
    });
    for (const m of this.materials) m.dispose();
  }
}

let scaffoldMat: THREE.Material | undefined;

/** Scaffold poles and green netting: see-through between the poles. */
function scaffoldMaterial(): THREE.Material {
  if (scaffoldMat) return scaffoldMat;
  const S = 64;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = S;
  const g = canvas.getContext("2d")!;
  g.fillStyle = `#${NETTING.getHexString()}66`;
  g.fillRect(0, 0, S, S);
  g.fillStyle = "#d9dde0";
  g.fillRect(0, 0, 6, S);
  const tex = new THREE.CanvasTexture(canvas);
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.colorSpace = THREE.SRGBColorSpace;
  scaffoldMat = new THREE.MeshLambertMaterial({ map: tex, transparent: true, side: THREE.DoubleSide, depthWrite: false });
  return scaffoldMat;
}

const materials = new Map<Facade, THREE.Material>();

/** One shared material per facade: vertex colours times a window texture. */
function material(facade: Facade): THREE.Material {
  let m = materials.get(facade);
  if (!m) {
    const map = facade === "plain" ? null : facadeTexture(facade, false);
    m = new THREE.MeshLambertMaterial({ vertexColors: true, map });
    nightLights(m, facade);
    materials.set(facade, m);
  }
  return m;
}

const masks = new Map<Facade, THREE.Texture>();

/**
 * Lights a facade's material after dark: its windows by who is in, and
 * anything built to glow (lanterns, signs, lit doors).
 */
function nightLights(m: THREE.Material, facade: Facade) {
  if (facade === "plain") return glowAtNight(m);
  let mask = masks.get(facade);
  if (!mask) masks.set(facade, (mask = facadeTexture(facade, true)));
  const mode: WindowMode = facade === "shop" ? "shop" : facade === "office" || facade === "glass" ? "office" : "mixed";
  glowAtNight(m, { mask, mode });
}

/**
 * A 128 px tile: one window bay by one storey, drawn on a canvas. White
 * where the wall is, so the building's colour shows through. With `mask`,
 * white only where the glass is and black elsewhere: the panes that light
 * up at night.
 */
function facadeTexture(facade: Facade, mask: boolean): THREE.Texture {
  const S = 128;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = S;
  const g = canvas.getContext("2d", { willReadFrequently: mask })!;
  g.fillStyle = "#ffffff";
  g.fillRect(0, 0, S, S);
  // Glass is drawn in a colour nothing else uses, to find it again for the mask.
  const MARK = "#ff00ff";
  const glass = (x: number, y: number, w: number, h: number) => {
    if (mask) {
      g.fillStyle = MARK;
      g.fillRect(x, y, w, h);
      return;
    }
    const grad = g.createLinearGradient(0, y, 0, y + h);
    grad.addColorStop(0, "#38485a");
    grad.addColorStop(1, "#5d7286");
    g.fillStyle = grad;
    g.fillRect(x, y, w, h);
  };
  // Canvas y runs down; texture v runs up, so the floor line is at the bottom.
  switch (facade) {
    case "house":
      glass(40, 30, 48, 58);
      g.fillStyle = "#f4f4f4";
      g.fillRect(62, 30, 4, 58); // mullion
      g.fillRect(36, 88, 56, 6); // sill
      break;
    case "flat":
      glass(30, 22, 68, 70);
      g.fillStyle = "#e9e9e9";
      g.fillRect(62, 22, 4, 70);
      // Balcony rail.
      g.fillStyle = "#c8c8c8";
      g.fillRect(18, 92, 92, 18);
      g.fillStyle = "#9a9a9a";
      g.fillRect(18, 92, 92, 3);
      break;
    case "office":
      glass(0, 0, S, 100);
      g.fillStyle = "#ffffff";
      g.fillRect(0, 100, S, 28); // spandrel
      g.fillStyle = "#dfe5ea";
      g.fillRect(0, 0, 4, S); // mullion
      break;
    case "shop":
      glass(8, 34, 112, 94);
      g.fillStyle = "#ffffff";
      g.fillRect(60, 34, 8, 94);
      g.fillStyle = "#2b3640";
      g.fillRect(70, 60, 30, 68); // door
      break;
    case "shed":
      for (let x = 0; x < S; x += 8) {
        g.fillStyle = x % 16 ? "#e6e6e6" : "#ffffff";
        g.fillRect(x, 0, 8, S);
      }
      // A high strip window.
      glass(0, 12, S, 14);
      break;
    case "brick": {
      // Courses of brick, a white-framed sash window and a stone lintel.
      g.fillStyle = "#e4e4e4";
      for (let y = 4; y < S; y += 8) g.fillRect(0, y, S, 1);
      for (let y = 0; y < S; y += 8) for (let x = (y / 8) % 2 ? 0 : 8; x < S; x += 16) g.fillRect(x, y, 1, 8);
      g.fillStyle = "#f6f4ee";
      g.fillRect(34, 22, 60, 76);
      glass(40, 28, 48, 66);
      g.fillStyle = "#f6f4ee";
      g.fillRect(40, 58, 48, 4);
      g.fillStyle = "#d8d2c4";
      g.fillRect(30, 14, 68, 9);
      break;
    }
    case "stone":
      // Tall French window with an iron railing, carved band at the floor.
      glass(42, 12, 44, 92);
      g.fillStyle = "#f2efe8";
      g.fillRect(62, 12, 4, 92);
      g.fillStyle = "#2a2b2d";
      g.fillRect(38, 86, 52, 3);
      for (let x = 40; x < 90; x += 6) g.fillRect(x, 86, 2, 18);
      g.fillStyle = "#e6e0d2";
      g.fillRect(0, 118, S, 10);
      break;
    case "ribbon":
      // A continuous band of glass across the whole bay.
      glass(0, 34, S, 58);
      g.fillStyle = "#e9e9e9";
      for (let x = 0; x < S; x += 32) g.fillRect(x, 34, 3, 58);
      break;
    case "deco":
      // Tall narrow window between strong piers, a dark spandrel below.
      glass(30, 10, 68, 92);
      g.fillStyle = "#6b6358";
      g.fillRect(30, 102, 68, 20);
      g.fillStyle = "#ffffff";
      g.fillRect(0, 0, 22, S);
      g.fillRect(106, 0, 22, S);
      break;
    case "brut":
      // A deep-set window: a shadowed reveal around the glass.
      g.fillStyle = "#d9d9d9";
      for (let y = 0; y < S; y += 10) g.fillRect(0, y, S, 1); // board marks
      g.fillStyle = "#5e5e5e";
      g.fillRect(18, 18, 92, 72);
      glass(26, 26, 76, 60);
      break;
    case "glass":
      // Floor-to-ceiling glazing with thin mullions.
      glass(0, 0, S, S);
      g.fillStyle = "#cfd6dc";
      g.fillRect(0, 0, 3, S);
      g.fillRect(0, 122, S, 6);
      break;
  }
  if (mask) {
    const img = g.getImageData(0, 0, S, S);
    const px = img.data;
    for (let i = 0; i < px.length; i += 4) {
      const on = px[i] === 255 && px[i + 1] === 0 && px[i + 2] === 255 ? 255 : 0;
      px[i] = px[i + 1] = px[i + 2] = on;
    }
    g.putImageData(img, 0, 0);
  }
  const tex = new THREE.CanvasTexture(canvas);
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.colorSpace = mask ? THREE.NoColorSpace : THREE.SRGBColorSpace;
  tex.anisotropy = 8;
  return tex;
}
