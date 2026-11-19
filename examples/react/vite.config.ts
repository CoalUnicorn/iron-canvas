import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  // The package resolves its Wasm file from import.meta.url. Pre-bundling the
  // package rewrites that URL and the browser cannot load the file.
  optimizeDeps: {
    exclude: ["iron-canvas-wasm"],
  },
  server: {
    allowedHosts: ["localhost."],
    fs: {
      allow: [resolve(import.meta.dirname, "../..")],
    },
  },
});
