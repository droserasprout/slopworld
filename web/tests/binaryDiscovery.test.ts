import { expect, it } from "vitest";
import { binaryPaths } from "../src/views/settings/binaryDiscovery";

it("matches daemon paths by name and distinguishes missing binaries from absent replies", () => {
  const paths = binaryPaths([
    { name: "Tmux", path: "/usr/bin/tmux" },
    { name: "moor", path: "" },
  ]);
  expect(paths.get("tmux")).toBe("/usr/bin/tmux");
  expect(paths.get("moor")).toBe("");
  expect(paths.get("bat")).toBeUndefined();
});
