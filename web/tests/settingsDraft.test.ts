import { expect, it } from "vitest";
import { configFields, configKey, configPatch, type ConfigField } from "../src/views/settings/ConfigPage";
import { Draft } from "../src/views/settings/draft";
import { create } from "@bufbuild/protobuf";
import { ConfigSchema } from "../src/protocol/gen/slopworld_pb";

it("rebases changed fields and retains edits made during a save", () => {
  const draft = new Draft();
  const accepted = { pager: "auto", editor: "vim", title: "old" };
  draft.load(accepted);
  draft.edit("pager", "less");
  const submitted = draft.changes();
  draft.edit("pager", "auto");
  draft.edit("title", "draft");
  draft.load({ pager: "auto", editor: "nano", title: "remote" });
  draft.acknowledge(submitted);
  expect(accepted.editor).toBe("vim");
  expect(draft.values.get()).toEqual({ pager: "auto", editor: "nano", title: "draft" });
  expect(draft.conflicts.get()).toEqual(["title"]);
  expect(draft.changes()).toEqual({ pager: "auto", title: "draft" });
  draft.discard();
  expect(draft.values.get()).toEqual({ pager: "less", editor: "nano", title: "remote" });
});

it("resets values and conflicts when moving to a different daemon", () => {
  const draft = new Draft();
  draft.load({ pager: "auto" });
  draft.edit("pager", "less");
  draft.load({ pager: "bat" });
  expect(draft.conflicts.get()).toEqual(["pager"]);
  const oldSave = draft.beginSave();
  draft.reset();
  expect(draft.saving.get()).toBe(false);
  const newSave = draft.beginSave();
  draft.endSave(oldSave);
  expect(draft.saving.get()).toBe(true);
  draft.endSave(newSave);
  draft.load({ pager: "moor" });
  expect(draft.changes()).toEqual({});
  expect(draft.conflicts.get()).toEqual([]);
  expect(draft.values.get()).toEqual({ pager: "moor" });
});

it("sends only selected daemon fields and preserves usage map keys verbatim", () => {
  const key = "provider.daily_limit~1";
  const path = `daemon.usage_items.${configKey(key)}`;
  const poll = `${path}.poll`;
  const interval = `${path}.interval_secs`;
  const fields: ConfigField[] = [
    { path: poll, label: "Poll", kind: "boolean" },
    { path: interval, label: "Interval", kind: "number", emptyNumber: true },
    { path: "codeLineNumbers", label: "Line numbers", local: true },
  ];
  const patch = configPatch({ [poll]: "false", [interval]: " ", codeLineNumbers: "true" }, fields);
  expect(patch.paths).toEqual([poll, interval]);
  expect(patch.values.daemon?.usageItems[key]).toMatchObject({ poll: false, intervalSecs: 0n });
  const config = create(ConfigSchema, { daemon: { usageItems: { [key]: { poll: true, intervalSecs: 400n } } } });
  expect(configFields(config, fields)).toMatchObject({ [poll]: "true", [interval]: "400" });
  expect(() => configPatch({ [interval]: "-5" }, fields)).toThrow("Enter a whole, nonnegative number.");
});

it("protects a newer edit that returns to the old base during a save", () => {
  const draft = new Draft();
  draft.load({ pager: "auto", editor: "vim" });
  draft.edit("pager", "less");
  const changes = draft.changes();
  const operation = draft.beginSave();
  draft.edit("pager", "auto");
  draft.load({ pager: "less", editor: "vim" });
  draft.acknowledge(changes);
  draft.load({ pager: "less", editor: "nano" });
  draft.endSave(operation);
  expect(draft.changes()).toEqual({ pager: "auto" });
  expect(draft.values.get()).toEqual({ pager: "auto", editor: "nano" });
});
