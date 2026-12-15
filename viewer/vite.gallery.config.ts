// Builds the model gallery on its own (no WebAssembly needed):
// `npm run gallery` writes dist-gallery/, whose gallery.html can be served
// or published as it is. Three.js loads from a CDN through an import map,
// so the build holds only the gallery and model code.
import { defineConfig } from "vite";
import { readFileSync } from "node:fs";

const three = JSON.parse(readFileSync("node_modules/three/package.json", "utf8"));
const cdn = `https://cdn.jsdelivr.net/npm/three@${three.version}`;
const imports = {
  three: `${cdn}/build/three.module.js`,
  "three/examples/jsm/": `${cdn}/examples/jsm/`,
};

export default defineConfig({
  base: "./",
  plugins: [
    {
      name: "three-from-cdn",
      transformIndexHtml: () => [
        { tag: "script", attrs: { type: "importmap" }, children: JSON.stringify({ imports }), injectTo: "head-prepend" },
      ],
    },
  ],
  build: {
    target: "es2022",
    outDir: "dist-gallery",
    rollupOptions: {
      input: { gallery: "gallery.html" },
      external: (id) => id === "three" || id.startsWith("three/"),
    },
  },
});
