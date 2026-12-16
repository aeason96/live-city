import { execSync } from "node:child_process";
import { defineConfig } from "vite";

/** The commit being built, stamped into bug reports (src/report.ts). */
function commit(): string {
  try {
    return execSync("git rev-parse --short HEAD", { stdio: ["ignore", "pipe", "ignore"] }).toString().trim();
  } catch {
    return "unknown";
  }
}

export default defineConfig({
  base: "./",
  define: { __COMMIT__: JSON.stringify(commit()) },
  worker: { format: "es" },
  build: {
    target: "es2022",
    chunkSizeWarningLimit: 800,
    // The city viewer, and the gallery of every model it draws.
    rollupOptions: { input: { main: "index.html", gallery: "gallery.html" } },
  },
});
