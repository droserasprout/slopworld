// Exercise one concept at a time. Keep the gallery free of live background clients.

import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const base = process.env.LANDING_URL || "http://127.0.0.1:8176/variants/";
const browser = await chromium.launch();
const failures = [];
try {
  const page = await browser.newPage({ deviceScaleFactor: 0.45 });
  page.setDefaultTimeout(8000);
  const requested = process.argv.slice(2);
  await page.goto(base);
  const names = await page.locator("option").evaluateAll((nodes) => nodes.map((node) => node.value));
  for (const name of requested.length ? requested : names) {
    const errors = [];
    const report = (error) => errors.push(error.message);
    const checkResponse = (response) => {
      if (response.status() >= 400) errors.push(response.status() + " " + response.url());
    };
    page.on("response", checkResponse);
    page.on("pageerror", report);
    try {
      assert(/^[a-z]+$/.test(name), name);
      await page.setViewportSize({ width: 1440, height: 960 });
      await page.goto(base + (names.includes(name) ? "?design=" + name + "&solo" : name + "/"));
      await page.waitForURL(
        (url) => url.pathname.endsWith("/" + name + "/") || url.searchParams.get("design") === name,
      );
      const frame = page.frameLocator("iframe").first();
      await frame.locator("#root > *").first().waitFor({ state: "attached" });
      await page.evaluate(() => document.fonts.ready);
      await page.waitForTimeout(1450);
      assert.equal(await frame.locator("html").getAttribute("data-theme"), "dark");
      await page.screenshot({
        type: "jpeg",
        quality: 86,
        path: fileURLToPath(new URL("../site/variants/previews/" + name + ".jpg", import.meta.url)),
      });
      for (const width of [1440, 1024, 768, 390, 320]) {
        await page.setViewportSize({ width, height: 840 });
        await page.evaluate(
          () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
        );
        const extra = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
        if (extra > 1) errors.push(width + "px overflow by " + extra);
      }
      const demo = page.frames().find((f) => new URL(f.url()).pathname.endsWith("/app/demo.html"));
      assert(demo, "Missing scripted client");
      assert.equal(await demo.evaluate(() => document.documentElement.style.cssText.includes("#97993f")), true);
      assert.deepEqual(errors, []);
      console.log(name, "OK");
    } catch (error) {
      failures.push(name);
      console.error(name, error.message);
    } finally {
      page.off("response", checkResponse);
      page.off("pageerror", report);
    }
  }
} finally {
  await browser.close();
}
assert.deepEqual(failures, []);
