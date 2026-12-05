import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  globalSetup: "./e2e/global-setup.ts",
  workers: 1, // The restart spec stops the daemon shared by this run.
  // Failure traces stay inspectable here; each run replaces the previous one.
  outputDir: "./e2e-results",
  use: {
    browserName: "chromium",
    launchOptions: { executablePath: process.env.SLOPWORLD_E2E_CHROMIUM },
  },
});
