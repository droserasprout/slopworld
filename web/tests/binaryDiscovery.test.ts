import { expect, it } from "vitest";
import { binaryPaths } from "../src/views/settings/binaryDiscovery";

it("matches daemon paths by name and distinguishes missing binaries from absent replies", () => {
  const paths = binaryPaths([
    { name: "Tmux", path: "/usr/bin/tmux" },
    { name: "gio", path: "" },
  ]);
  expect(paths.get("tmux")).toBe("/usr/bin/tmux");
  expect(paths.get("gio")).toBe("");
  expect(paths.get("songrec")).toBeUndefined();
});
