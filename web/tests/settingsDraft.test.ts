import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { expect, it } from "vitest";
import { Hub } from "../src/hub/hub";
import { Resource } from "../src/hub/resource";
import {
  AckSchema,
  ConfigSchema,
  EventSchema,
  type PresetRequest,
  PresetRequestSchema,
  type PresetsReply,
  PresetsReplySchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";
import {
  type ConfigField,
  configFields,
  configKey,
  configPatch,
  DaemonSettings,
  normalizeNumberEdits,
} from "../src/views/settings/ConfigPage";
import { Draft } from "../src/views/settings/draft";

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

it("saves a number as the daemon stores it, so the saved field raises no conflict later", () => {
  const fields: ConfigField[] = [{ path: "n", label: "N", kind: "number" }];
  const draft = new Draft();
  draft.load({ n: "30" });
  // Only spaces around the stored value: nothing to save.
  draft.edit("n", " 30");
  normalizeNumberEdits(draft, fields);
  expect(draft.changes()).toEqual({});
  draft.edit("n", " 040 ");
  normalizeNumberEdits(draft, fields);
  const submitted = draft.changes();
  expect(submitted).toEqual({ n: "40" });
  expect(draft.values.get()).toEqual({ n: "40" });
  draft.acknowledge(submitted);
  // A later edit, then the daemon's reread of the saved value: no conflict.
  draft.edit("n", "50");
  draft.load({ n: "40" });
  expect(draft.conflicts.get()).toEqual([]);
  // Text that is not a number is left for validation to report.
  draft.edit("n", " x");
  normalizeNumberEdits(draft, fields);
  expect(draft.changes()).toEqual({ n: " x" });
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

it("rereads the daemon config when any client's settings change lands, so open drafts see conflicts", async () => {
  const reads: string[] = [];
  let handlers: SocketHandlers | null = null;
  const transport: Transport = {
    kind: "browser",
    async http(method, path) {
      if (path === "/api/config") reads.push(`${method} ${path}`);
      return new Uint8Array();
    },
    async connect(next): Promise<DaemonSocket> {
      handlers = next;
      return { send() {}, close() {} };
    },
  };
  const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
  const hub = new Hub(transport, { setTimeout: () => 0, clearTimeout: () => {} });
  hub.start();
  await tick();
  const settings = new DaemonSettings(hub);
  settings.config.retain();
  await tick();
  expect(reads).toEqual(["GET /api/config"]);
  handlers!.message(toBinary(EventSchema, create(EventSchema, { payload: { case: "library", value: {} } })));
  await tick();
  expect(reads).toEqual(["GET /api/config", "GET /api/config"]);
  hub.stop();
});

it("refuses a sandbox environment override that names a variable twice", async () => {
  const { setenvError } = await import("../src/views/settings/pages/sandbox");
  expect(setenvError("FOO=a\nBAR=b")).toBeUndefined();
  expect(setenvError("FOO=a\nFOO=b")).toBe("FOO is set more than once.");
  expect(setenvError("not a pair")).toBe("Use NAME=value on each line.");
});

it("saves a preset's edits onto the daemon's current definition, keeping fields changed elsewhere", async () => {
  const { savePresetChanges } = await import("../src/views/settings/PresetEditor");
  const { sandboxPresetForm } = await import("../src/views/settings/pages/sandbox");
  const puts: PresetRequest[] = [];
  const transport: Transport = {
    kind: "browser",
    async http(method, _path, body) {
      if (method === "PUT") puts.push(fromBinary(PresetRequestSchema, body!));
      return toBinary(AckSchema, create(AckSchema, { ok: true }));
    },
    async connect(): Promise<DaemonSocket> {
      return { send() {}, close() {} };
    },
  };
  const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
  const hub = new Hub(transport, { setTimeout: () => 0, clearTimeout: () => {} });
  hub.start();
  await tick();
  // The form loaded `rw = [a]`; another writer has since added `b`.
  let rw = ["a"];
  const presets = new Resource<PresetsReply>(hub, {
    load: async () => create(PresetsReplySchema, { presets: [{ name: "dev", source: "user", rw }] }),
  });
  presets.retain();
  await tick();
  rw = ["a", "b"];
  await savePresetChanges(hub, presets, { kind: "sandbox_presets", ...sandboxPresetForm }, "dev", {
    description: "edited",
  });
  const sent = puts[0]?.definition;
  expect(sent?.case).toBe("sandbox");
  expect(sent?.value).toMatchObject({ description: "edited", rw: ["a", "b"] });

  // A preset removed elsewhere is not recreated from the form.
  rw = [];
  const gone = new Resource<PresetsReply>(hub, {
    load: async () => create(PresetsReplySchema, { presets: rw.length ? [{ name: "dev", source: "user" }] : [] }),
  });
  rw = ["a"];
  gone.retain();
  await tick();
  rw = [];
  await expect(
    savePresetChanges(hub, gone, { kind: "sandbox_presets", ...sandboxPresetForm }, "dev", { description: "x" }),
  ).rejects.toThrow("removed on the daemon");
  expect(puts).toHaveLength(1);
  hub.stop();
});
