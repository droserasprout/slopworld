import { expect, it } from "vitest";
import { presetHierarchy } from "../src/views/settings/presetHierarchy";

it("nests single local dependencies and global's parts under global, and keeps missing parents, cycles and bundles visible", () => {
  const entries = [
    { name: "leaf", requires: ["global"] },
    { name: "global", requires: ["part"] },
    { name: "part", requires: [] },
    { name: "one", requires: ["two"] },
    { name: "two", requires: ["one"] },
    { name: "missing", requires: ["elsewhere"] },
    { name: "bundle", requires: ["global", "leaf"] },
  ];
  expect(presetHierarchy(entries).map(({ entry, depth }) => [entry.name, depth])).toEqual([
    ["global", 0],
    ["leaf", 1],
    ["part", 1],
    ["bundle", 0],
    ["missing", 0],
    ["one", 0],
    ["two", 0],
  ]);
});
