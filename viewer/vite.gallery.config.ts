// Builds the model gallery on its own (no WebAssembly needed):
// `npm run gallery` writes dist-gallery/, whose gallery.html can be served
// or published as it is.
import { defineConfig } from "vite";

export default defineConfig({
  base: "./",
  build: {
    target: "es2022",
    outDir: "dist-gallery",
    chunkSizeWarningLimit: 800,
    rollupOptions: { input: { gallery: "gallery.html" } },
  },
});
