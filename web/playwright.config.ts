import { defineConfig } from "@playwright/test";

// Boots the real Studio server (release build if present) serving web/dist.
const bin = process.env.TWIN_STUDIO_BIN ?? "../target/release/twin-studio";
const port = Number(process.env.TWIN_E2E_PORT ?? 8199);

export default defineConfig({
  testDir: "e2e",
  timeout: 60_000,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: { baseURL: `http://127.0.0.1:${port}`, trace: "retain-on-failure", screenshot: "only-on-failure" },
  webServer: {
    command: `${bin} serve --port ${port} --gdb-port 0 --web-dir dist --scenario-dir ../scenarios --firmware ../firmware/build/demo.elf --log warn`,
    url: `http://127.0.0.1:${port}/api/health`,
    reuseExistingServer: !process.env.CI,
    timeout: 30_000,
  },
  projects: [
    { name: "desktop", use: { browserName: "chromium", viewport: { width: 1600, height: 1000 }, colorScheme: "dark" } },
    { name: "mobile", use: { browserName: "chromium", viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true }, grep: /@mobile/ },
  ],
});
