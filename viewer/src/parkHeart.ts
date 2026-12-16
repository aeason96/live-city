// Where a park's heart (its pond, or a clearing with benches) goes, so
// that it stays wholly inside the park, and how paths stop at its shore.
// No drawing here, so it runs under Node for tests (viewer/test/parks.mjs).

type P = [number, number];

const dist = (a: P, b: P) => Math.hypot(a[0] - b[0], a[1] - b[1]);

/** Half the width of a park path, metres (as `parks.ts` draws them). */
export const PATH_HALF_M = 1.2;
/** Radius of the clearing in a small park, metres. */
export const CLEARING_M = 3.5;

/** How far past a pond's water its shore path and benches reach, metres. */
const POND_RIM_M = 2 * PATH_HALF_M + 1.5;
/** How far past a clearing its benches reach, metres. */
const CLEARING_RIM_M = 1.5;
/** The smallest pond worth digging, and the smallest clearing, radius in metres. */
const POND_MIN_M = 4;
const CLEARING_MIN_M = 2;

/**
 * Where a park's heart goes and how big: a pond of up to `pondWant`
 * metres' radius (0: none), else a clearing, centred on one of
 * `candidates` (nearest `mid` first), so that it and its rim lie wholly
 * in the park (`inPark`). Undefined if not even the smallest clearing fits.
 */
export function heartSpot(candidates: P[], mid: P, inPark: (p: P) => boolean, pondWant: number): { centre: P; radius: number; pond: boolean } | undefined {
  const order = [...candidates].sort((a, b) => dist(a, mid) - dist(b, mid)).slice(0, 40);
  const fits = (c: P, r: number) => {
    if (!inPark(c)) return false;
    for (let k = 0; k < 24; k++) {
      const a = (k * Math.PI) / 12;
      if (!inPark([c[0] + r * Math.cos(a), c[1] + r * Math.sin(a)])) return false;
    }
    return true;
  };
  // The largest radius from `want` down to `min` that fits at `c`, in half metres.
  const largest = (c: P, want: number, min: number, rim: number) => {
    for (let r = want; r >= min; r -= 0.5) if (fits(c, r + rim)) return r;
    return 0;
  };
  for (const [want, min, rim, pond] of [
    [pondWant, POND_MIN_M, POND_RIM_M, true],
    [CLEARING_M, CLEARING_MIN_M, CLEARING_RIM_M, false],
  ] as const) {
    if (want < min) continue;
    let best: { centre: P; radius: number; pond: boolean } | undefined;
    for (const c of order) {
      const r = largest(c, want, min, rim);
      if (r > (best?.radius ?? 0)) best = { centre: c, radius: r, pond };
      if (r >= want) break;
    }
    if (best) return best;
  }
  return undefined;
}

/** The parts of segment a-q outside the circle round `c` of radius `r`. */
export function outsideCircle([a, q]: [P, P], c: P, r: number): [P, P][] {
  const [dx, dy] = [q[0] - a[0], q[1] - a[1]];
  const [fx, fy] = [a[0] - c[0], a[1] - c[1]];
  const A = dx * dx + dy * dy;
  if (A < 1e-9) return dist(a, c) < r ? [] : [[a, q]];
  const B = 2 * (fx * dx + fy * dy);
  const C = fx * fx + fy * fy - r * r;
  const disc = B * B - 4 * A * C;
  if (disc <= 0) return [[a, q]];
  const t0 = Math.max(0, (-B - Math.sqrt(disc)) / (2 * A));
  const t1 = Math.min(1, (-B + Math.sqrt(disc)) / (2 * A));
  if (t0 >= t1) return [[a, q]];
  const at = (t: number): P => [a[0] + dx * t, a[1] + dy * t];
  const out: [P, P][] = [];
  if (t0 > 1e-6) out.push([a, at(t0)]);
  if (t1 < 1 - 1e-6) out.push([at(t1), q]);
  return out;
}
