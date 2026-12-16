// What a click with a placing tool would put where: the lot under the
// cursor (for a park or public building) and whether a station can stand
// at a street corner. The editor shows a see-through model of the answer
// before the click. These mirror the simulation's own checks
// (`Land::parcel_at`, `City::station_fits`); the simulation still decides.
// No drawing here, so it runs under Node for tests.

type Point = [number, number];

/** Floats per lot record in `Sim.lots`: x0, y0, x1, y1, depth, area, lane, public. */
export const LOT_STRIDE = 8;

/** One laid-out lot, as `Sim.lots` reports it. */
export interface LotInfo {
  /** Its index among the records. */
  index: number;
  /** Front start, front end, back end, back start, metres. */
  corners: [Point, Point, Point, Point];
  area: number;
  /** No van can reach it (an alley lot). */
  lane: boolean;
  /** What the city keeps there: 0 nothing, 1 park, 2 school, 3 library, 4 clinic. */
  public: number;
}

/** Corners of lot record `i`: the lot reaches back on the left of its front. */
export function lotInfo(lots: ArrayLike<number>, i: number): LotInfo {
  const r = i * LOT_STRIDE;
  const [x0, y0, x1, y1, depth] = [lots[r], lots[r + 1], lots[r + 2], lots[r + 3], lots[r + 4]];
  const len = Math.hypot(x1 - x0, y1 - y0) || 1e-6;
  const [bx, by] = [(-(y1 - y0) / len) * depth, ((x1 - x0) / len) * depth];
  return {
    index: i,
    corners: [
      [x0, y0],
      [x1, y1],
      [x1 + bx, y1 + by],
      [x0 + bx, y0 + by],
    ],
    area: lots[r + 5],
    lane: lots[r + 6] === 1,
    public: lots[r + 7],
  };
}

/** The lot under `p`, as `Land::parcel_at` finds it (the first that holds it), if any. */
export function lotAt(lots: ArrayLike<number>, [x, y]: Point): LotInfo | undefined {
  const n = Math.floor(lots.length / LOT_STRIDE);
  for (let i = 0; i < n; i++) {
    const r = i * LOT_STRIDE;
    const [x0, y0, x1, y1, depth] = [lots[r], lots[r + 1], lots[r + 2], lots[r + 3], lots[r + 4]];
    const [dx, dy] = [x1 - x0, y1 - y0];
    const len = Math.hypot(dx, dy);
    if (len <= 0 || depth <= 0) continue;
    const [rx, ry] = [x - x0, y - y0];
    const along = (rx * dx + ry * dy) / len;
    const back = (-rx * dy + ry * dx) / len;
    if (along >= 0 && along <= len && back >= 0 && back <= depth) return lotInfo(lots, i);
  }
  return undefined;
}

/**
 * Street kinds (as `Sim.streets` numbers them) each vehicle's station
 * needs one of at its corner: buses drive (local, avenue, expressway),
 * trams run where people walk (car-free, local, avenue, alley), a subway
 * station can go by any street.
 */
const STATION_STREETS: number[][] = [
  [1, 2, 3],
  [0, 1, 2, 5],
  [0, 1, 2, 3, 5],
];

/** Whether a station for `vehicle` (0 bus, 1 tram, 2 metro) can stand where streets of `kinds` meet. */
export function stationFits(vehicle: number, kinds: number[]): boolean {
  return kinds.some((k) => STATION_STREETS[vehicle]?.includes(k));
}
