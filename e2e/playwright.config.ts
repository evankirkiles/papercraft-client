import { defineConfig } from "@playwright/test";

const PORT = Number(process.env.E2E_PORT ?? 4173);

export default defineConfig({
  testDir: "./tests",
  globalSetup: "./support/buildServer.ts",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  // Never retried: a flaky test is a bug in the test or the app, and a retry
  // would hide it.
  retries: 0,
  // Everything is drawn on the CPU, so more workers than this fight over it.
  workers: process.env.CI ? 2 : 4,
  reporter: process.env.CI
    ? [["github"], ["html", { open: "never" }]]
    : [["list"], ["html", { open: "never" }]],
  use: {
    baseURL: `http://localhost:${PORT}`,
    // The default headless shell loses the WebGPU device, so use full Chromium.
    // Software rendering makes every machine draw the same thing.
    channel: "chromium",
    launchOptions: {
      args: ["--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader"],
    },
    viewport: { width: 1000, height: 700 },
    deviceScaleFactor: 1,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  webServer: {
    command: `pnpm --filter @paperarium/editor preview --outDir dist-e2e --port ${PORT} --strictPort`,
    port: PORT,
    reuseExistingServer: false,
  },
});
