import { defineConfig } from "@playwright/test";

const IS_LINUX = process.platform === "linux";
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
      // On Linux most setups draw a garbage canvas and then lose the device. A
      // headed window with the page composited on the CPU works.
      // Machines without a display need `xvfb-run`, with a screen big enough
      // that the X pointer, which starts at its centre, is outside the window:
      // its moves would land in the middle of the tests' own. See ci.yml.
      headless: !IS_LINUX,
      args: [
        "--enable-unsafe-webgpu",
        "--use-webgpu-adapter=swiftshader",
        ...(IS_LINUX
          ? [
              "--ignore-gpu-blocklist",
              "--disable-gpu-compositing",
              "--window-position=0,0",
            ]
          : []),
      ],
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
