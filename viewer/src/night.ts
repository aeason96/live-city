// Day and night in the scene: the sky dome (gradient, sun, moon and
// stars), the sun and sky lights, and the city's own lights after dark:
// lit windows, lamps, lanterns, signs and vehicle lights. Everything that
// glows does so in its own material's shader from a few shared uniforms,
// so night adds no lights to the scene and no draw calls beyond the sky
// and the pools of light under street lamps. Drawing only; no rules.
import * as THREE from "three";
import { type Daylight, occupancy } from "./daylight";

/**
 * Uniforms every glowing material shares: how dark it is (0..1) and the
 * share of homes, shops and workplaces with the lights on.
 */
export const NIGHT = {
  uNight: { value: 0 },
  uOcc: { value: new THREE.Vector3(0, 0, 0) },
};

/** How a facade's windows light up after dark. */
export type WindowMode = "mixed" | "shop" | "office";

const HASH = /* glsl */ `
float nightHash(vec3 p) {
  p = fract(p * vec3(0.1031, 0.1030, 0.0973));
  p += dot(p, p.yxz + 33.33);
  return fract((p.x + p.y) * p.z);
}
`;

/**
 * Makes a Lambert material glow after dark:
 * - every vertex with a `glow` colour (see `MeshBuilder.glow`) gives off
 *   that light, scaled by how dark it is;
 * - with `windows`, its map's glass (white in `mask`) lights up window by
 *   window: each window, picked by its texture cell and the building's
 *   `win` attribute, is on or off by the share of rooms in use now.
 * Call again on a clone: `onBeforeCompile` is not copied.
 */
export function glowAtNight(mat: THREE.Material, windows?: { mask: THREE.Texture; mode: WindowMode }) {
  const key = windows ? `night-win-${windows.mode}` : "night-glow";
  mat.customProgramCacheKey = () => key;
  mat.onBeforeCompile = (shader) => {
    shader.uniforms.uNight = NIGHT.uNight;
    shader.uniforms.uOcc = NIGHT.uOcc;
    if (windows) shader.uniforms.uWinMask = { value: windows.mask };
    shader.vertexShader = shader.vertexShader
      .replace(
        "#include <common>",
        `#include <common>
attribute vec3 glow;
varying vec3 vGlow;
${windows ? "attribute vec3 win;\nflat varying vec3 vWin;\nflat varying float vWall;" : ""}`,
      )
      .replace(
        "#include <begin_vertex>",
        `#include <begin_vertex>
vGlow = glow;
${windows ? "vWin = win;\nvWall = floor(dot(normal, vec3(3.1, 1.7, 7.3)) * 10.0 + 0.5);" : ""}`,
      );
    const winCode = windows
      ? `{
  float glass = texture(uWinMask, vMapUv).r;
  vec2 cell = floor(vMapUv + 0.001);
  // Flat varyings and whole numbers: the same for every pixel of a window.
  float id = floor(vWin.z * 997.0) + vWall;
  float r = nightHash(vec3(cell, id));
  ${
    windows.mode === "shop"
      ? "float p = uOcc.y;"
      : "float p = vWin.x * uOcc.x + vWin.y * uOcc.y + max(0.0, 1.0 - vWin.x - vWin.y) * uOcc.z;"
  }
  float r2 = nightHash(vec3(cell.yx + 7.0, id + 0.5));
  ${
    windows.mode === "office"
      ? "vec3 lamp = 0.65 * mix(vec3(0.75, 0.86, 1.0), vec3(1.0, 0.9, 0.72), r2);"
      : "vec3 lamp = mix(vec3(1.0, 0.62, 0.3), vec3(1.0, 0.84, 0.58), r2);"
  }
  float dim = 0.6 + 0.4 * fract(r2 * 7.0);
  totalEmissiveRadiance += glass * step(r, p) * dim * uNight * lamp * 1.15;
}`
      : "";
    shader.fragmentShader = shader.fragmentShader
      .replace(
        "#include <common>",
        `#include <common>
uniform float uNight;
uniform vec3 uOcc;
varying vec3 vGlow;
${HASH}
${windows ? "uniform sampler2D uWinMask;\nflat varying vec3 vWin;\nflat varying float vWall;" : ""}`,
      )
      .replace(
        "#include <emissivemap_fragment>",
        `#include <emissivemap_fragment>
totalEmissiveRadiance += vGlow * uNight;
${winCode}`,
      );
  };
  mat.needsUpdate = true;
}

const SKY_VERT = /* glsl */ `
varying vec3 vDir;
void main() {
  vDir = position;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
}
`;

const SKY_FRAG = /* glsl */ `
uniform vec3 uHorizon;
uniform vec3 uZenith;
uniform vec3 uSun;
uniform vec3 uSunGlow;
uniform float uSunUp;
uniform vec3 uMoon;
uniform float uMoonUp;
uniform float uStars;
varying vec3 vDir;
${HASH}
void main() {
  vec3 d = normalize(vDir);
  float h = max(d.y, 0.0);
  vec3 col = mix(uHorizon, uZenith, pow(h, 0.55));
  // The sun: a bright disc in a wide warm glow.
  float s = max(dot(d, uSun), 0.0);
  col += uSunGlow * (0.45 * pow(s, 10.0) + 0.25 * pow(s, 2.0) * (1.0 - h)) * uSunUp;
  col = mix(col, vec3(1.0, 0.97, 0.9), smoothstep(0.99955, 0.9997, s) * uSunUp);
  // The moon and a faint halo.
  float m = max(dot(d, uMoon), 0.0);
  col += vec3(0.16, 0.2, 0.3) * pow(m, 80.0) * uMoonUp;
  col = mix(col, vec3(0.92, 0.94, 1.0), smoothstep(0.99975, 0.99985, m) * uMoonUp);
  // Stars: one in a few hundred cells of the sky, of varied brightness.
  vec3 q = d * 140.0;
  vec3 c = floor(q);
  float r = nightHash(c);
  vec3 j = vec3(nightHash(c + 1.7), nightHash(c + 3.1), nightHash(c + 5.3));
  float star = step(0.975, r) * smoothstep(0.16, 0.04, length(fract(q) - 0.2 - 0.6 * j));
  col += vec3(0.95, 0.95, 1.0) * star * (0.4 + 3.0 * (r - 0.975) / 0.025) * uStars * smoothstep(0.02, 0.2, d.y);
  gl_FragColor = vec4(col, 1.0);
}
`;

/**
 * The sky around the camera, and the light it and the sun cast. Colours
 * of the sky are written as they are shown (sRGB); everything else is
 * linear, as three.js wants.
 */
export class Sky {
  readonly dome: THREE.Mesh;
  private uniforms = {
    uHorizon: { value: new THREE.Color() },
    uZenith: { value: new THREE.Color() },
    uSun: { value: new THREE.Vector3(0, 1, 0) },
    uSunGlow: { value: new THREE.Color() },
    uSunUp: { value: 1 },
    uMoon: { value: new THREE.Vector3(0, 1, 0) },
    uMoonUp: { value: 0 },
    uStars: { value: 0 },
  };
  /** The light shown last, to skip redrawing when it did not change. */
  private shown = "";

  constructor() {
    const mat = new THREE.ShaderMaterial({
      uniforms: this.uniforms,
      vertexShader: SKY_VERT,
      fragmentShader: SKY_FRAG,
      side: THREE.BackSide,
      depthTest: false,
      depthWrite: false,
      fog: false,
    });
    this.dome = new THREE.Mesh(new THREE.SphereGeometry(1, 32, 16), mat);
    this.dome.frustumCulled = false;
    this.dome.renderOrder = -1000;
    this.dome.scale.setScalar(1000);
    // Always centred on the camera, so it never comes nearer.
    this.dome.onBeforeRender = (_r, _s, camera) => {
      this.dome.position.copy(camera.position);
      this.dome.updateMatrixWorld();
    };
  }

  /**
   * Sets the sky and lights for `d`. Returns false when nothing visible
   * changed since last time (no need to draw again).
   */
  apply(d: Daylight, sun: THREE.DirectionalLight, hemi: THREE.HemisphereLight, scene: THREE.Scene): boolean {
    // Changes smaller than this are invisible; a paused clock costs nothing.
    const sig = [d.elevation.toFixed(2), d.hours.toFixed(2)].join();
    if (sig === this.shown) return false;
    this.shown = sig;
    const u = this.uniforms;
    u.uHorizon.value.setRGB(...d.horizon);
    u.uZenith.value.setRGB(...d.zenith);
    u.uSun.value.set(...d.sun);
    u.uSunGlow.value.setRGB(1.0, 0.75 - 0.25 * Math.max(0, 1 - d.elevation / 15), 0.45);
    u.uSunUp.value = THREE.MathUtils.smoothstep(d.elevation, -4, 1);
    u.uMoon.value.set(...d.moon);
    u.uMoonUp.value = d.stars;
    u.uStars.value = d.stars;
    const fog = scene.fog as THREE.Fog | null;
    fog?.color.setRGB(...d.horizon, THREE.SRGBColorSpace);
    (scene.background as THREE.Color | null)?.setRGB(...d.horizon, THREE.SRGBColorSpace);
    sun.color.setRGB(...d.keyColor, THREE.SRGBColorSpace);
    sun.intensity = d.keyIntensity;
    hemi.color.setRGB(...d.skyColor, THREE.SRGBColorSpace);
    hemi.groundColor.setRGB(...d.groundColor, THREE.SRGBColorSpace);
    hemi.intensity = d.skyIntensity;
    NIGHT.uNight.value = d.night;
    const o = occupancy(d.hours);
    NIGHT.uOcc.value.set(o.home, o.shop, o.work);
    for (const m of POOL_MATERIALS) {
      m.opacity = d.night;
      m.visible = d.night > 0.01;
    }
    return true;
  }
}

/** Materials of light thrown on the ground: as bright as it is dark. */
const POOL_MATERIALS: THREE.Material[] = [];

/** Fades `m` in as it gets dark and hides it by day (it is drawn added on top). */
export function fadeWithNight(m: THREE.Material) {
  m.opacity = NIGHT.uNight.value;
  m.visible = NIGHT.uNight.value > 0.01;
  POOL_MATERIALS.push(m);
}

let poolTexture: THREE.Texture | undefined;
/** A soft round spot, brightest in the middle. */
function poolSpot(): THREE.Texture {
  if (poolTexture) return poolTexture;
  const S = 64;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = S;
  const g = canvas.getContext("2d")!;
  const grad = g.createRadialGradient(S / 2, S / 2, 0, S / 2, S / 2, S / 2);
  grad.addColorStop(0, "rgba(255,255,255,1)");
  grad.addColorStop(0.35, "rgba(255,255,255,0.55)");
  grad.addColorStop(1, "rgba(255,255,255,0)");
  g.fillStyle = grad;
  g.fillRect(0, 0, S, S);
  poolTexture = new THREE.CanvasTexture(canvas);
  return poolTexture;
}

/**
 * A material for pools of light on the ground, added on top of what is
 * there: warm sodium-like white, faded in as it gets dark.
 */
export function poolMaterial(color = 0xffc98a, strength = 0.45): THREE.MeshBasicMaterial {
  const m = new THREE.MeshBasicMaterial({
    map: poolSpot(),
    color: new THREE.Color(color).multiplyScalar(strength),
    transparent: true,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
    fog: false,
    polygonOffset: true,
    polygonOffsetFactor: -4,
    polygonOffsetUnits: -8,
  });
  fadeWithNight(m);
  return m;
}
