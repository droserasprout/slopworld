import { expect, it } from "vitest";
import { servedEntry } from "../src/app/bundleUpdates";

it("reads the hashed entry script from a served index.html", () => {
  const html =
    '<script type="module" crossorigin src="/assets/index-B-C_BF9m.js"></script><link href="/assets/index-x.css">';
  expect(servedEntry(html)).toBe("/assets/index-B-C_BF9m.js");
  expect(servedEntry('<script type="module" src="/src/main.tsx"></script>')).toBeUndefined();
});
