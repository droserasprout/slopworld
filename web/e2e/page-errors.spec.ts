import { test } from "./fixtures";

// The shared fixture's self-check: an uncaught error in a page must fail its test.

test("an uncaught page error fails the test", async ({ page }) => {
  test.fail();
  await page.setContent("<p>fixture check</p>");
  const thrown = page.waitForEvent("pageerror");
  await page.evaluate(() => {
    setTimeout(() => {
      throw new Error("fixture self-check");
    });
  });
  await thrown;
});

test("a console error in a second context fails the test", async ({ browser }) => {
  test.fail();
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    const logged = page.waitForEvent("console");
    await page.evaluate(() => console.error("fixture self-check"));
    await logged;
  } finally {
    await context.close();
  }
});
