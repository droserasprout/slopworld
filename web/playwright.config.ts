import { readdirSync } from "node:fs";
import { defineConfig } from "@playwright/test";

// One project per spec file: a project change starts a new worker, and the worker-scoped
// fixture in e2e/fixtures.ts gives each worker its own daemon, so no file sees another's state.
const specs = readdirSync(new URL("./e2e", import.meta.url))
  .filter((name) => name.endsWith(".spec.ts"))
  // The longest file first, so that it does not run on alone at the end.
  .sort((a, b) => Number(b === "watching.spec.ts") - Number(a === "watching.spec.ts"));

export default defineConfig({
  testDir: "./e2e",
  globalSetup: "./e2e/global-setup.ts",
  // Limits only end a hung test: a busy CI runner takes several times as long as a desktop,
  // and a tight limit would make a passing test a race against the clock.
  timeout: 120_000,
  expect: { timeout: 20_000 },
  // Specs share the machine with their daemons and browsers; override with --workers.
  workers: 4,
  // A committed `test.only` would run one test and report the whole suite green.
  forbidOnly: true,
  // Failure traces stay inspectable here; each run replaces the previous one.
  outputDir: "./e2e-results",
  use: {
    browserName: "chromium",
    // Below the test's own limit, so that a click that hangs fails on its own line.
    actionTimeout: 60_000,
    // Color mode defaults to System: pin the OS preference so specs see the dark slot
    // whatever the host or headless browser prefers.
    colorScheme: "dark",
    launchOptions: { executablePath: process.env.SLOPWORLD_E2E_CHROMIUM },
  },
  projects: specs.map((name) => ({ name: name.replace(/\.spec\.ts$/, ""), testMatch: `**/${name}` })),
});
