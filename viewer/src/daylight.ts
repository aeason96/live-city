// Where the sun is and how the sky and city look at a time of day. Pure
// numbers, no three.js, so it can be tested under Node
// (viewer/test/daylight.mjs). Drawing only; no simulation rules.

/** Latitude of the town, degrees north: a temperate city. */
export const LATITUDE_DEG = 45;
/** The sun's declination, degrees: a day in late April or mid August. */
export const DECLINATION_DEG = 12;
/**
 * Clock time of solar noon, hours: summer time puts it about half past
 * twelve, so the morning rush is in daylight and evenings are long.
 */
export const SOLAR_NOON_H = 12.5;

const RAD = Math.PI / 180;

/**
 * Unit vector towards the sun at `hours` on the clock, in scene axes:
 * x east, y up, z south (scene z is minus simulation y, which is north).
 */
export function sunDirection(hours: number): [number, number, number] {
  const h = (hours - SOLAR_NOON_H) * 15 * RAD;
  const [lat, dec] = [LATITUDE_DEG * RAD, DECLINATION_DEG * RAD];
  const east = -Math.cos(dec) * Math.sin(h);
  const north = Math.sin(dec) * Math.cos(lat) - Math.cos(dec) * Math.cos(h) * Math.sin(lat);
  const up = Math.sin(dec) * Math.sin(lat) + Math.cos(dec) * Math.cos(h) * Math.cos(lat);
  return [east, up, -north];
}

/** The sun's height above the horizon at `hours`, degrees. */
export function sunElevation(hours: number): number {
  return Math.asin(sunDirection(hours)[1]) / RAD;
}

/** Clock hours of sunrise and sunset (the sun's centre on the horizon). */
export function sunriseSunset(): [number, number] {
  const [lat, dec] = [LATITUDE_DEG * RAD, DECLINATION_DEG * RAD];
  const h = Math.acos(-Math.tan(lat) * Math.tan(dec)) / RAD / 15;
  return [SOLAR_NOON_H - h, SOLAR_NOON_H + h];
}

type RGB = [number, number, number];

function smoothstep(a: number, b: number, x: number): number {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
}

const rgb = (hex: number): RGB => [((hex >> 16) & 255) / 255, ((hex >> 8) & 255) / 255, (hex & 255) / 255];

/** Linear interpolation through `[x, value]` keys sorted by x, clamped at the ends. */
function through<T extends number | RGB>(keys: [number, T][], x: number): T {
  if (x <= keys[0][0]) return keys[0][1];
  for (let i = 1; i < keys.length; i++) {
    const [x1, v1] = keys[i];
    if (x <= x1) {
      const [x0, v0] = keys[i - 1];
      const t = (x - x0) / (x1 - x0);
      if (typeof v0 === "number") return (v0 + ((v1 as number) - v0) * t) as T;
      return (v0 as RGB).map((c, k) => c + ((v1 as RGB)[k] - c) * t) as T;
    }
  }
  return keys[keys.length - 1][1];
}

// Sky colours by the sun's elevation (degrees): day, golden hour, sunset,
// civil, nautical and astronomical twilight, night.
const HORIZON: [number, RGB][] = [
  [-18, rgb(0x0b1020)],
  [-10, rgb(0x161d36)],
  [-5, rgb(0x3d3d62)],
  [-1, rgb(0xb8705a)],
  [2, rgb(0xf0a070)],
  [8, rgb(0xf2d2b0)],
  [20, rgb(0xcfd8dc)],
];
const ZENITH: [number, RGB][] = [
  [-18, rgb(0x03050d)],
  [-10, rgb(0x080d22)],
  [-4, rgb(0x1d2a52)],
  [2, rgb(0x4f6c9c)],
  [12, rgb(0x7fa2c8)],
  [25, rgb(0x9ab8d4)],
];
// Sunlight: reddened near the horizon.
const SUNLIGHT: [number, RGB][] = [
  [0, rgb(0xff8a4a)],
  [6, rgb(0xffbf80)],
  [15, rgb(0xffe6c8)],
  [30, rgb(0xfff4e0)],
];
// Light from the whole sky (hemisphere light): sky side and ground side.
const SKYLIGHT: [number, RGB][] = [
  [-12, rgb(0x34446e)],
  [-4, rgb(0x5a6490)],
  [2, rgb(0xd9b6a8)],
  [12, rgb(0xffffff)],
];
const GROUNDLIGHT: [number, RGB][] = [
  [-12, rgb(0x1a1c26)],
  [0, rgb(0x5a5048)],
  [12, rgb(0x8d8a7a)],
];

/** Everything about the light at one moment. Colours are linear-ish 0..1 RGB. */
export interface Daylight {
  /** Clock hours, 0..24. */
  hours: number;
  /** Sun elevation, degrees. */
  elevation: number;
  /** Unit vector to the sun (scene axes, see `sunDirection`). */
  sun: RGB;
  /** Unit vector to the moon, high in the south-west sky. */
  moon: RGB;
  /** Direction the one shadow-casting light comes from: the sun, or the moon at night. */
  key: RGB;
  keyColor: RGB;
  keyIntensity: number;
  skyColor: RGB;
  groundColor: RGB;
  skyIntensity: number;
  /** Sky at the horizon (and the fog) and overhead. */
  horizon: RGB;
  zenith: RGB;
  /**
   * How dark it is, 0 in daylight to 1 at night: lights come on from
   * sunset through civil twilight and go off again at dawn.
   */
  night: number;
  /** How visible the stars are, 0..1. */
  stars: number;
}

/** The moon, fixed for the night: 40 degrees up in the south-west. */
const MOON: RGB = (() => {
  const [el, az] = [40 * RAD, 225 * RAD]; // azimuth from north, clockwise
  return [Math.cos(el) * Math.sin(az), Math.sin(el), -Math.cos(el) * Math.cos(az)];
})();

/** Lowest the sunlight's direction goes, degrees: below this shadows would run across the whole town. */
const MIN_KEY_ELEVATION = 7;

/** The light at `seconds` since midnight (any number; wraps by the day). */
export function daylight(seconds: number): Daylight {
  const hours = (((seconds / 3600) % 24) + 24) % 24;
  const sun = sunDirection(hours);
  const elevation = Math.asin(sun[1]) / RAD;
  // The sun's light fades out just after sunset, the moon's comes in after.
  const sunPart = smoothstep(-3, 10, elevation);
  const moonPart = 1 - smoothstep(-9, -3, elevation);
  let key: RGB;
  if (elevation > -3) {
    // Keep the sunlight a little above the horizon, along the sun's bearing.
    const flat = Math.hypot(sun[0], sun[2]) || 1;
    const el = Math.max(elevation, MIN_KEY_ELEVATION) * RAD;
    key = [(sun[0] / flat) * Math.cos(el), Math.sin(el), (sun[2] / flat) * Math.cos(el)];
  } else key = MOON;
  const sunColor = through(SUNLIGHT, elevation);
  const moonColor = rgb(0x9db4e0);
  const keyColor = elevation > -3 ? sunColor : moonColor;
  const keyIntensity = elevation > -3 ? 2.2 * sunPart : 0.55 * moonPart;
  return {
    hours,
    elevation,
    sun,
    moon: MOON,
    key,
    keyColor,
    keyIntensity,
    skyColor: through(SKYLIGHT, elevation),
    groundColor: through(GROUNDLIGHT, elevation),
    skyIntensity: through<number>([[-12, 0.95], [-2, 1.0], [6, 1.3], [15, 1.6]], elevation),
    horizon: through(HORIZON, elevation),
    zenith: through(ZENITH, elevation),
    night: 1 - smoothstep(-6, 3, elevation),
    stars: 1 - smoothstep(-12, -4, elevation),
  };
}

/**
 * Share of rooms with the light on at `hours`, by what the building is
 * used for: homes are lit in the early morning and through the evening,
 * shops while open and dimmer after, offices, workshops and civic
 * buildings through the working day and a few late into the night.
 * Lights only show once it is dark enough (`Daylight.night`).
 */
export function occupancy(hours: number): { home: number; shop: number; work: number } {
  const h = ((hours % 24) + 24) % 24;
  const home = through<number>(
    [[0, 0.12], [1.5, 0.06], [5, 0.06], [6.5, 0.4], [8, 0.35], [9, 0.15], [16, 0.15], [18, 0.6], [20, 0.75], [22, 0.6], [23.5, 0.25], [24, 0.12]],
    h,
  );
  const shop = through<number>([[0, 0.25], [2, 0.12], [7, 0.12], [9, 0.9], [19, 0.9], [21, 0.55], [23, 0.35], [24, 0.25]], h);
  const work = through<number>([[0, 0.08], [6, 0.08], [8, 0.85], [17, 0.85], [19, 0.4], [21, 0.15], [24, 0.08]], h);
  return { home, shop, work };
}
