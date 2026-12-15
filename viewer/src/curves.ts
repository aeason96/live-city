// Road shapes for the drawing preview. The simulation decides where a
// curve's nodes go (crates/network/src/curve.rs); these only trace the
// same curves finely so the preview shows what will be built.

export type Point = [number, number];

const lerp = (a: Point, b: Point, t: number): Point => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
export const dist = (a: Point, b: Point) => Math.hypot(a[0] - b[0], a[1] - b[1]);

/** A quadratic bend: leaves `a` towards `c`, reaches `b` from it. */
export function bend(a: Point, c: Point, b: Point): Point[] {
  const n = Math.min(256, Math.max(16, Math.ceil((dist(a, c) + dist(c, b)) / 4)));
  const out: Point[] = [];
  for (let k = 0; k <= n; k++) {
    const t = k / n;
    out.push(lerp(lerp(a, c, t), lerp(c, b, t), t));
  }
  return out;
}

/** A smooth path through every point: centripetal Catmull-Rom, as the simulation draws it. */
export function freeform(points: Point[]): Point[] {
  const pts = points.filter((p, i) => i === 0 || dist(p, points[i - 1]) > 0.5);
  if (pts.length < 3) return pts;
  const n = pts.length;
  const ext = (a: Point, b: Point): Point => [2 * a[0] - b[0], 2 * a[1] - b[1]];
  const get = (i: number): Point => (i < 0 ? ext(pts[0], pts[1]) : i >= n ? ext(pts[n - 1], pts[n - 2]) : pts[i]);
  const knot = (a: Point, b: Point) => Math.max(Math.sqrt(dist(a, b)), 1e-3);
  const out: Point[] = [pts[0]];
  for (let i = 0; i < n - 1; i++) {
    const [p0, p1, p2, p3] = [get(i - 1), get(i), get(i + 1), get(i + 2)];
    const t1 = knot(p0, p1);
    const t2 = t1 + knot(p1, p2);
    const t3 = t2 + knot(p2, p3);
    const steps = Math.min(128, Math.max(8, Math.ceil(dist(p1, p2) / 4)));
    for (let k = 1; k <= steps; k++) {
      const t = t1 + ((t2 - t1) * k) / steps;
      const a1 = lerp(p0, p1, t / t1);
      const a2 = lerp(p1, p2, (t - t1) / (t2 - t1));
      const a3 = lerp(p2, p3, (t - t2) / (t3 - t2));
      const b1 = lerp(a1, a2, t / t2);
      const b2 = lerp(a2, a3, (t - t1) / (t3 - t1));
      out.push(lerp(b1, b2, (t - t1) / (t2 - t1)));
    }
    out[out.length - 1] = p2;
  }
  return out;
}

/** A closed ring round `c`, starting due east like the simulation's. */
export function circle(c: Point, r: number): Point[] {
  const n = Math.min(256, Math.max(48, Math.ceil((2 * Math.PI * r) / 6)));
  const out: Point[] = [];
  for (let k = 0; k <= n; k++) {
    const a = (2 * Math.PI * (k % n)) / n;
    out.push([c[0] + r * Math.cos(a), c[1] + r * Math.sin(a)]);
  }
  return out;
}

export function length(points: Point[]): number {
  let l = 0;
  for (let i = 1; i < points.length; i++) l += dist(points[i - 1], points[i]);
  return l;
}

/** Closest point to `p` on segment a-b, and how far it is. */
export function project(p: Point, a: Point, b: Point): [Point, number] {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const len2 = dx * dx + dy * dy;
  const t = len2 > 0 ? Math.min(1, Math.max(0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2)) : 0;
  const q: Point = [a[0] + t * dx, a[1] + t * dy];
  return [q, dist(p, q)];
}
