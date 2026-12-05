import { expect, it } from "vitest";
import { presetWarning } from "../src/views/settings/presetWarnings";

it("inherits the strongest warning across sources, handles cycles and retains newlines", () => {
  const root = {
    name: "user",
    requires: ["credentials", "missing", "tmux"],
    warningLevel: "sensitive",
    escapes: "A local path.\nAnother local path.",
  };
  const dependencies = [
    { name: "credentials", requires: ["user"], daemonConfig: true },
    { name: "tmux", requires: ["credentials"], tmux: true },
  ];
  const warning = presetWarning(root, [...dependencies, root]);
  expect(warning.tone).toBe("host-control");
  expect(warning.details).toContain("Sensitive access via user: A local path.\nAnother local path.");
  expect(warning.details.match(/via credentials/g)).toHaveLength(1);
  expect(warning.details).toContain("Host control via tmux");
});

it("shows sensitive access and treats unrecognized severities as host control", () => {
  const root = { name: "app", warningLevel: "sensitive", requires: [] };
  expect(presetWarning(root, []).tone).toBe("warn");
  expect(presetWarning({ ...root, warningLevel: "future" }, []).tone).toBe("host-control");
  expect(presetWarning({ ...root, warningLevel: "none" }, []).tone).toBeUndefined();
});
