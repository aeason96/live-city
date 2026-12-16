// Traffic signals: a pole on the kerb of each signalised approach with a
// mast arm holding a three-lamp head over the lanes, facing the oncoming
// traffic. Drawn twice life size so they read from a distance. Which lamp is lit
// comes from the simulation (`Sim.signal_lights`); no rules here.
import * as THREE from "three";
import { MeshBuilder } from "./mesh";
import { CARRIAGEWAY_M } from "./roads";

/** Signals are drawn this many times life size. */
export const SIGNAL_SCALE = 2;
/** Values per approach record: node, from, phase. */
export const APPROACH_STRIDE = 3;
/** The pole stands this far back from the junction's carriageway edge, behind the crossing, metres. */
const BEHIND_JUNCTION_M = 5;
/** And this far out from the kerb line. */
const OUT_FROM_KERB_M = 0.8;
/** Mast arm length before scaling, metres. */
const ARM_M = 3.2;

const HOUSING = new THREE.Color(0x23272b);
const POLE = new THREE.Color(0x6b7177);
/** Lamp colours lit and unlit: red, amber, green. */
const LIT = [0xff2a1f, 0xffb400, 0x2bff6a].map((c) => new THREE.Color(c));
const DIM = [0x3a1512, 0x3a2b0e, 0x123a1c].map((c) => new THREE.Color(c));
/** Lamp lit for each light state the simulation reports (0 green, 1 amber, 2 red). */
const LAMP_FOR_STATE = [2, 1, 0];
/** Lamp heights before scaling, top to bottom. */
const LAMP_Y = [5.15, 4.75, 4.35];

/**
 * Pole and arm in a frame where traffic approaches along +x and the pole
 * is at the origin on the kerb to the right; the arm reaches left (-z)
 * over the lanes, and the head faces back down the street (-x).
 */
function poleGeometry(): THREE.BufferGeometry {
  const b = new MeshBuilder();
  b.box(-0.09, -0.09, 0.09, 0.09, 0, 5.6, POLE);
  b.box(-0.06, -ARM_M, 0.06, 0, 5.45, 5.57, POLE);
  b.box(-0.12, -ARM_M - 0.25, 0.12, -ARM_M + 0.25, 4.1, 5.45, HOUSING);
  return b.geometry().scale(SIGNAL_SCALE, SIGNAL_SCALE, SIGNAL_SCALE);
}

/** One lamp lens on the face of the head, at height `y`. */
function lampGeometry(y: number): THREE.BufferGeometry {
  const b = new MeshBuilder();
  const white = new THREE.Color(1, 1, 1);
  b.box(-0.17, -ARM_M - 0.16, -0.12, -ARM_M + 0.16, y - 0.16, y + 0.16, white);
  return b.geometry().scale(SIGNAL_SCALE, SIGNAL_SCALE, SIGNAL_SCALE);
}

export class SignalHeads {
  readonly group = new THREE.Group();
  private poles?: THREE.InstancedMesh;
  private lamps: THREE.InstancedMesh[] = [];
  private count = 0;

  /**
   * Places a signal on every approach. `approaches` holds [node, from,
   * phase] records; `streets` the street records [a, b, kind, edge] for
   * widths; `pos` gives a node's scene position and `level` the street
   * height at a scene point.
   */
  set(
    approaches: Uint32Array,
    streets: Uint32Array,
    positions: Float32Array,
    pos: (n: number) => [number, number],
    level: (sx: number, sz: number) => number,
  ) {
    this.dispose();
    const n = Math.floor(approaches.length / APPROACH_STRIDE);
    this.count = n;
    if (n === 0) return;
    // Junction half-width (the widest street meeting there) and the half
    // width of each street, as the street surfaces are drawn.
    const radius = new Map<number, number>();
    const half = new Map<string, number>();
    for (let i = 0; i + 3 < streets.length; i += 4) {
      const [a, b, kind] = [streets[i], streets[i + 1], streets[i + 2]];
      const h = (CARRIAGEWAY_M[kind] ?? 0) / 2;
      for (const x of [a, b]) radius.set(x, Math.max(radius.get(x) ?? 0, h));
      half.set(`${a}-${b}`, h);
      half.set(`${b}-${a}`, h);
    }
    const mat = new THREE.MeshLambertMaterial({ vertexColors: true });
    this.poles = new THREE.InstancedMesh(poleGeometry(), mat, n);
    const lampMat = new THREE.MeshBasicMaterial({ vertexColors: true });
    this.lamps = LAMP_Y.map((y) => new THREE.InstancedMesh(lampGeometry(y), lampMat, n));
    const m = new THREE.Matrix4();
    const q = new THREE.Quaternion();
    const p = new THREE.Vector3();
    const s = new THREE.Vector3(1, 1, 1);
    const up = new THREE.Vector3(0, 1, 0);
    for (let k = 0; k < n; k++) {
      const [node, from] = [approaches[k * APPROACH_STRIDE], approaches[k * APPROACH_STRIDE + 1]];
      // Direction of travel in simulation metres (y north).
      const [nx, ny] = [positions[2 * node], positions[2 * node + 1]];
      const [fx, fy] = [positions[2 * from], positions[2 * from + 1]];
      const len = Math.hypot(nx - fx, ny - fy) || 1;
      const [dx, dy] = [(nx - fx) / len, (ny - fy) / len];
      const back = (radius.get(node) ?? 4) + BEHIND_JUNCTION_M;
      const out = (half.get(`${from}-${node}`) ?? 4) + OUT_FROM_KERB_M;
      // Back from the junction, out to the right of travel: (dy, -dx).
      const [x, y] = [nx - dx * back + dy * out, ny - dy * back - dx * out];
      const [sx0, sz0] = pos(node);
      const [sx, sz] = [sx0 + (x - nx), sz0 - (y - ny)];
      p.set(sx, level(sx, sz), sz);
      q.setFromAxisAngle(up, Math.atan2(dy, dx));
      m.compose(p, q, s);
      this.poles.setMatrixAt(k, m);
      for (const lamp of this.lamps) {
        lamp.setMatrixAt(k, m);
        lamp.setColorAt(k, DIM[0]);
      }
    }
    for (const mesh of [this.poles, ...this.lamps]) {
      mesh.castShadow = mesh === this.poles;
      mesh.instanceMatrix.needsUpdate = true;
      if (mesh.instanceColor) mesh.instanceColor.needsUpdate = true;
      this.group.add(mesh);
    }
    this.show(new Uint8Array(n));
  }

  /** Lights one lamp per approach: 0 green, 1 amber, 2 red (one per approach, in record order). */
  show(lights: Uint8Array) {
    if (!this.count || lights.length !== this.count) return;
    for (let k = 0; k < this.count; k++) {
      const lit = LAMP_FOR_STATE[lights[k]] ?? 0;
      this.lamps.forEach((lamp, i) => lamp.setColorAt(k, i === lit ? LIT[i] : DIM[i]));
    }
    for (const lamp of this.lamps) if (lamp.instanceColor) lamp.instanceColor.needsUpdate = true;
  }

  dispose() {
    for (const mesh of [this.poles, ...this.lamps]) {
      if (!mesh) continue;
      this.group.remove(mesh);
      mesh.geometry.dispose();
      mesh.dispose();
    }
    this.poles = undefined;
    this.lamps = [];
    this.count = 0;
  }
}
