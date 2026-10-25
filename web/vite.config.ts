import { defineConfig } from "vitest/config";

// In development the Studio server runs separately (`cargo run -p twin-studio -- serve`);
// the dev server proxies the API and the telemetry WebSocket to it.
const backend = process.env.TWIN_BACKEND ?? "http://127.0.0.1:8080";

export default defineConfig({
  server: {
    port: 5173,
    proxy: {
      "/api": backend,
      "/metrics": backend,
      "/ws": { target: backend.replace(/^http/, "ws"), ws: true },
    },
  },
  build: {
    target: "es2022",
    sourcemap: true,
    chunkSizeWarningLimit: 900,
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
