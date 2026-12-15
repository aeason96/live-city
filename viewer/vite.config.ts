import { defineConfig } from "vite";

export default defineConfig({
  base: "./",
  worker: { format: "es" },
  build: {
    target: "es2022",
    chunkSizeWarningLimit: 800,
    // The city viewer, and the gallery of every model it draws.
    rollupOptions: { input: { main: "index.html", gallery: "gallery.html" } },
  },
});
