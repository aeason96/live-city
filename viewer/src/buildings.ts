// Buildings drawn so their use is plain to see: homes with pitched roofs or
// balconied apartment blocks, shops with glass fronts and awnings, glass
// office blocks, workshops with sawtooth roofs, and civic buildings with
// green copper roofs. A home or office over shops gets a shop front on its
// ground floor. Draws the building records it is given; no rules here.
import * as THREE from "three";
import { MeshBuilder, hash01, pick } from "./mesh";

export const STRIDE = 9; // floats per building record
const STOREY_M = 3.2;
const SHOP_STOREY_M = 4.2;

const HOUSING = 0;
const RETAIL = 1;
const OFFICE = 2;
const WORKSHOP = 3;
const CIVIC = 4;

const hex = (cs: number[]) => cs.map((c) => new THREE.Color(c));
const HOUSE_WALL = hex([0xf1e6d2, 0xe9d6b6, 0xf4f0e8, 0xdcc0a0, 0xc98c6c, 0xe3d3bb, 0xd6dccf]);
const HOUSE_ROOF = hex([0x8e4b3a, 0x6f4a3c, 0x59606a, 0x9c5d44, 0x4f5358]);
const FLAT_WALL = hex([0xd8c4a8, 0xc39f83, 0xb2664c, 0xe6dccb, 0xa97b69, 0xcfc8bc]);
const SHOP_WALL = hex([0xf3e7d1, 0xece4d6, 0xf4d8b2, 0xe0e6e9]);
const AWNING = hex([0xb83a2e, 0x227a4a, 0x2a6aa0, 0xd08a1c, 0x7b3f8e, 0x2b8a8a]);
const OFFICE_WALL = hex([0xd0dce8, 0xbccbdb, 0xdfe3e8, 0xc4d6d6]);
const SHED_WALL = hex([0xbab4a7, 0xa9adab, 0xc4b79c, 0x9fa9a2, 0xb9a48c]);
const CIVIC_WALL = new THREE.Color(0xece6d8);
const COPPER = new THREE.Color(0x5c9a85);
const FLAT_ROOFS = hex([0x85878a, 0x9a968f, 0x74777a, 0xa6a39b]);
const ROOF_UNIT = new THREE.Color(0xa3a6a9);
const GLAZING = new THREE.Color(0x4d6170);
const SHED_ROOF = new THREE.Color(0x8e9396);

type Facade = "house" | "flat" | "office" | "shop" | "shed" | "plain";

/** Window bay width (m) for each facade texture. */
const BAY: Record<Facade, number> = { house: 3.2, flat: 3.6, office: 3, shop: 5, shed: 4, plain: 0 };

/**
 * Builds every building into a few merged meshes, one per facade texture.
 * `toScene` maps simulation metres to scene x/z.
 */
export function buildBuildings(records: Float32Array, toScene: (x: number, y: number) => [number, number]): THREE.Group {
  const parts: Record<Facade, MeshBuilder> = {
    house: new MeshBuilder(),
    flat: new MeshBuilder(),
    office: new MeshBuilder(),
    shop: new MeshBuilder(),
    shed: new MeshBuilder(),
    plain: new MeshBuilder(),
  };
  const count = records.length / STRIDE;
  for (let i = 0; i < count; i++) {
    const r = i * STRIDE;
    const [nx, nz] = toScene(records[r], records[r + 1]);
    // Sit the building on the block corner opposite the street node, so it
    // does not cover the intersection.
    const [cx, cz] = [nx + 50, nz - 50];
    const side = Math.sqrt(records[r + 2]);
    const floors = Math.max(1, Math.round(records[r + 3]));
    const uses = Array.from(records.subarray(r + 4, r + 9));
    building(parts, cx, cz, side, floors, uses, hash01(records[r], records[r + 1]));
  }
  const group = new THREE.Group();
  for (const facade of Object.keys(parts) as Facade[]) {
    const b = parts[facade];
    if (b.vertexCount === 0) continue;
    const mesh = new THREE.Mesh(b.geometry(), material(facade));
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    group.add(mesh);
  }
  return group;
}

function building(
  parts: Record<Facade, MeshBuilder>,
  cx: number,
  cz: number,
  side: number,
  floors: number,
  uses: number[],
  t: number,
) {
  const total = uses.reduce((a, b) => a + b, 0) || 1;
  const main = uses.indexOf(Math.max(...uses));
  // Shops on the ground floor of a taller home or office building: at
  // least a fifth of a ground floor's space is retail.
  const footprint = side * side;
  const shopsBelow = main !== RETAIL && floors >= 2 && uses[RETAIL] >= 0.2 * footprint && uses[RETAIL] / total < 0.6;
  const h = side / 2;
  const [x0, z0, x1, z1] = [cx - h, cz - h, cx + h, cz + h];
  const tt = (k: number) => hash01(t * 1000, k);

  switch (main) {
    case HOUSING:
      if (floors <= 3 && !shopsBelow) houses(parts, x0, z0, x1, z1, floors, t);
      else apartments(parts, x0, z0, x1, z1, floors, shopsBelow, t);
      break;
    case RETAIL:
      shop(parts, x0, z0, x1, z1, floors, t);
      break;
    case OFFICE: {
      const wall = pick(OFFICE_WALL, tt(1));
      const base = shopsBelow ? shopFront(parts, x0, z0, x1, z1, t) : 0;
      const top = base + (floors - (shopsBelow ? 1 : 0)) * STOREY_M;
      // Taller blocks step back above a two-storey podium.
      const inset = floors >= 6 ? 2.5 : 0;
      const podium = inset > 0 ? base + 2 * STOREY_M : base;
      if (podium > base) {
        parts.office.walls(x0, z0, x1, z1, base, podium, wall, BAY.office, STOREY_M);
        parts.plain.top(x0, z0, x1, z1, podium, flatRoof(t));
      }
      parts.office.walls(x0 + inset, z0 + inset, x1 - inset, z1 - inset, podium, top, wall, BAY.office, STOREY_M);
      parts.plain.top(x0 + inset, z0 + inset, x1 - inset, z1 - inset, top, flatRoof(t));
      roofUnits(parts.plain, cx, cz, side - 2 * inset, top, tt(2));
      break;
    }
    case WORKSHOP:
      workshop(parts, x0, z0, x1, z1, floors, t);
      break;
    case CIVIC:
    default:
      civic(parts, x0, z0, x1, z1, floors);
  }
}

/** Low-rise homes: the lot split into houses about 14 m apart, with gardens between. */
function houses(parts: Record<Facade, MeshBuilder>, x0: number, z0: number, x1: number, z1: number, floors: number, t: number) {
  const n = Math.max(1, Math.min(4, Math.round((x1 - x0) / 14)));
  const [cell, cellZ] = [(x1 - x0) / n, (z1 - z0) / n];
  const gap = n > 1 ? 2.5 : 0;
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      const k = hash01(t * 1000, i, j);
      const ax = x0 + i * cell + gap / 2;
      const az = z0 + j * cellZ + gap / 2;
      const [bx, bz] = [ax + cell - gap, az + cellZ - gap];
      // Each house a little different: depth, storeys, colours.
      const shrink = (cellZ - gap) * 0.15 * hash01(k, 7);
      const top = Math.max(1, floors - (hash01(k, 3) < 0.25 ? 1 : 0)) * STOREY_M;
      const wall = pick(HOUSE_WALL, hash01(k, 1));
      const roof = pick(HOUSE_ROOF, hash01(k, 2));
      parts.house.walls(ax, az + shrink, bx, bz, 0, top, wall, BAY.house, STOREY_M);
      gable(parts.plain, ax, az + shrink, bx, bz, top, wall, roof, hash01(k, 4) < 0.5);
    }
  }
}

/** An apartment block: balconied windows, a flat roof and roof plant. */
function apartments(
  parts: Record<Facade, MeshBuilder>,
  x0: number,
  z0: number,
  x1: number,
  z1: number,
  floors: number,
  shopsBelow: boolean,
  t: number,
) {
  const wall = pick(FLAT_WALL, hash01(t, 1));
  const base = shopsBelow ? shopFront(parts, x0, z0, x1, z1, t) : 0;
  const top = base + (floors - (shopsBelow ? 1 : 0)) * STOREY_M;
  parts.flat.walls(x0, z0, x1, z1, base, top, wall, BAY.flat, STOREY_M);
  parts.plain.top(x0, z0, x1, z1, top, flatRoof(t));
  // A low parapet so the roof reads as a roof.
  parts.plain.walls(x0, z0, x1, z1, top, top + 0.8, wall.clone().multiplyScalar(0.9));
  roofUnits(parts.plain, (x0 + x1) / 2, (z0 + z1) / 2, x1 - x0, top, hash01(t, 2));
}

/** A shop or shopping hall: tall glass ground floor, awnings, flat roof. */
function shop(parts: Record<Facade, MeshBuilder>, x0: number, z0: number, x1: number, z1: number, floors: number, t: number) {
  const top = shopFront(parts, x0, z0, x1, z1, t);
  let roof = top;
  if (floors > 1) {
    roof = top + (floors - 1) * STOREY_M;
    parts.flat.walls(x0, z0, x1, z1, top, roof, pick(SHOP_WALL, hash01(t, 3)), BAY.flat, STOREY_M);
  }
  parts.plain.top(x0, z0, x1, z1, roof, flatRoof(t));
  parts.plain.walls(x0, z0, x1, z1, roof, roof + 1, pick(SHOP_WALL, hash01(t, 3)));
  roofUnits(parts.plain, (x0 + x1) / 2, (z0 + z1) / 2, x1 - x0, roof, hash01(t, 2));
}

/**
 * A ground floor of shop windows with an awning above them on every side.
 * Returns the height of its top.
 */
function shopFront(parts: Record<Facade, MeshBuilder>, x0: number, z0: number, x1: number, z1: number, t: number): number {
  const top = SHOP_STOREY_M;
  parts.shop.walls(x0, z0, x1, z1, 0, top, pick(SHOP_WALL, hash01(t, 5)), BAY.shop, SHOP_STOREY_M);
  const awning = pick(AWNING, hash01(t, 6));
  const [y1, y0, out] = [3.3, 2.7, 1.6];
  const p = parts.plain;
  // One sloping awning per side, from the wall down and out.
  p.face([[x0, y1, z1], [x0, y0, z1 + out], [x1, y0, z1 + out], [x1, y1, z1]], awning, [0, 1, 1]);
  p.face([[x1, y1, z1], [x1 + out, y0, z1], [x1 + out, y0, z0], [x1, y1, z0]], awning, [1, 1, 0]);
  p.face([[x1, y1, z0], [x1, y0, z0 - out], [x0, y0, z0 - out], [x0, y1, z0]], awning, [0, 1, -1]);
  p.face([[x0, y1, z0], [x0 - out, y0, z0], [x0 - out, y0, z1], [x0, y1, z1]], awning, [-1, 1, 0]);
  return top;
}

/** A workshop or warehouse: a tall shed with a sawtooth roof and glazing. */
function workshop(parts: Record<Facade, MeshBuilder>, x0: number, z0: number, x1: number, z1: number, floors: number, t: number) {
  const wall = pick(SHED_WALL, hash01(t, 1));
  const eave = Math.max(6, floors * 4);
  parts.shed.walls(x0, z0, x1, z1, 0, eave, wall, BAY.shed, eave);
  // Teeth run along x: each rises from z to z + w with a glazed back.
  const teeth = Math.max(2, Math.round((z1 - z0) / 9));
  const w = (z1 - z0) / teeth;
  const rise = 3.5;
  const p = parts.plain;
  for (let k = 0; k < teeth; k++) {
    const [za, zb] = [z0 + k * w, z0 + (k + 1) * w];
    // Sloped roof facing +z and up, rising toward za.
    p.face([[x0, eave + rise, za], [x0, eave, zb], [x1, eave, zb], [x1, eave + rise, za]], SHED_ROOF, [0, 1, 0]);
    // Glazed upright facing -z at za.
    p.face([[x1, eave, za], [x0, eave, za], [x0, eave + rise, za], [x1, eave + rise, za]], GLAZING, [0, 0, -1]);
    // Triangular ends.
    p.face([[x0, eave, za], [x0, eave, zb], [x0, eave + rise, za]], wall, [-1, 0, 0]);
    p.face([[x1, eave, zb], [x1, eave, za], [x1, eave + rise, za]], wall, [1, 0, 0]);
  }
  // A chimney on some sheds.
  if (hash01(t, 9) < 0.5) {
    const [cx, cz] = [x1 - 4, z0 + 4];
    p.box(cx - 0.8, cz - 0.8, cx + 0.8, cz + 0.8, 0, eave + rise + 8, new THREE.Color(0x8c6a58));
  }
}

/** A civic building: stone walls and a green copper hipped roof. */
function civic(parts: Record<Facade, MeshBuilder>, x0: number, z0: number, x1: number, z1: number, floors: number) {
  const top = floors * STOREY_M * 1.3;
  parts.flat.walls(x0, z0, x1, z1, 0, top, CIVIC_WALL, BAY.flat, STOREY_M * 1.3);
  const [cx, cz] = [(x0 + x1) / 2, (z0 + z1) / 2];
  const apex: [number, number, number] = [cx, top + (x1 - x0) * 0.3, cz];
  const p = parts.plain;
  p.face([[x0, top, z1], [x1, top, z1], apex], COPPER, [0, 1, 1]);
  p.face([[x1, top, z1], [x1, top, z0], apex], COPPER, [1, 1, 0]);
  p.face([[x1, top, z0], [x0, top, z0], apex], COPPER, [0, 1, -1]);
  p.face([[x0, top, z0], [x0, top, z1], apex], COPPER, [-1, 1, 0]);
}

/**
 * A pitched roof over a rectangle, ridge along its longer side (or the
 * other when `turn`), with gable ends in the wall colour.
 */
function gable(
  b: MeshBuilder,
  x0: number,
  z0: number,
  x1: number,
  z1: number,
  y: number,
  wall: THREE.Color,
  roof: THREE.Color,
  turn: boolean,
) {
  const o = 0.4; // eaves overhang
  const alongX = x1 - x0 >= z1 - z0 ? !turn : turn;
  if (alongX) {
    const zm = (z0 + z1) / 2;
    const ridge = y + (z1 - z0) * 0.4;
    b.face([[x0 - o, y, z1 + o], [x1 + o, y, z1 + o], [x1 + o, ridge, zm], [x0 - o, ridge, zm]], roof, [0, 1, 1]);
    b.face([[x1 + o, y, z0 - o], [x0 - o, y, z0 - o], [x0 - o, ridge, zm], [x1 + o, ridge, zm]], roof, [0, 1, -1]);
    b.face([[x1, y, z1], [x1, y, z0], [x1, ridge, zm]], wall, [1, 0, 0]);
    b.face([[x0, y, z0], [x0, y, z1], [x0, ridge, zm]], wall, [-1, 0, 0]);
  } else {
    const xm = (x0 + x1) / 2;
    const ridge = y + (x1 - x0) * 0.4;
    b.face([[x1 + o, y, z1 + o], [x1 + o, y, z0 - o], [xm, ridge, z0 - o], [xm, ridge, z1 + o]], roof, [1, 1, 0]);
    b.face([[x0 - o, y, z0 - o], [x0 - o, y, z1 + o], [xm, ridge, z1 + o], [xm, ridge, z0 - o]], roof, [-1, 1, 0]);
    b.face([[x0, y, z1], [x1, y, z1], [xm, ridge, z1]], wall, [0, 0, 1]);
    b.face([[x1, y, z0], [x0, y, z0], [xm, ridge, z0]], wall, [0, 0, -1]);
  }
}

/** A flat roof's colour, varied per building. */
function flatRoof(t: number): THREE.Color {
  return pick(FLAT_ROOFS, hash01(t, 11));
}

/** A few plant boxes on a flat roof. */
function roofUnits(b: MeshBuilder, cx: number, cz: number, side: number, y: number, t: number) {
  const n = 1 + Math.floor(t * 3);
  for (let k = 0; k < n; k++) {
    const s = 2 + 3 * hash01(t, k, 1);
    const x = cx + (hash01(t, k, 2) - 0.5) * (side - 2 * s - 4);
    const z = cz + (hash01(t, k, 3) - 0.5) * (side - 2 * s - 4);
    b.box(x - s, z - s, x + s, z + s, y, y + 1.5 + hash01(t, k, 4), ROOF_UNIT);
  }
}

const materials = new Map<Facade, THREE.Material>();

/** One shared material per facade: vertex colours times a window texture. */
function material(facade: Facade): THREE.Material {
  let m = materials.get(facade);
  if (!m) {
    const map = facade === "plain" ? null : facadeTexture(facade);
    m = new THREE.MeshLambertMaterial({ vertexColors: true, map });
    materials.set(facade, m);
  }
  return m;
}

/**
 * A 128 px tile: one window bay by one storey, drawn on a canvas. White
 * where the wall is, so the building's colour shows through.
 */
function facadeTexture(facade: Facade): THREE.Texture {
  const S = 128;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = S;
  const g = canvas.getContext("2d")!;
  g.fillStyle = "#ffffff";
  g.fillRect(0, 0, S, S);
  const glass = (x: number, y: number, w: number, h: number) => {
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
  }
  const tex = new THREE.CanvasTexture(canvas);
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 8;
  return tex;
}
