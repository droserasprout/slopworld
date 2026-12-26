import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { expect, it } from "vitest";
import { Hub } from "../src/hub/hub";
import {
  AckSchema,
  ConfigResultSchema,
  ConfigSchema,
  EventSchema,
  type PresetRequest,
  PresetRequestSchema,
  PresetsReplySchema,
  SandboxSwitchSchema,
  UsageSnapshotSchema,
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
import { fakeHub } from "./fake-hub";
import { tick } from "./support";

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
  draft.edit("n", " 30");
  normalizeNumberEdits(draft, fields);
  expect(draft.changes()).toEqual({});
  draft.edit("n", " 040 ");
  normalizeNumberEdits(draft, fields);
  const submitted = draft.changes();
  expect(submitted).toEqual({ n: "40" });
  expect(draft.values.get()).toEqual({ n: "40" });
  draft.acknowledge(submitted);
  draft.edit("n", "50");
  draft.load({ n: "40" });
  expect(draft.conflicts.get()).toEqual([]);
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
  const { createLaunchCatalog } = await import("../src/app/services/catalog");
  const puts: PresetRequest[] = [];
  // The daemon's list; `null` once the preset is deleted there.
  let rw: string[] | null = ["a"];
  const transport: Transport = {
    kind: "browser",
    async http(method, path, body) {
      if (method === "PUT") puts.push(fromBinary(PresetRequestSchema, body!));
      if (method === "GET" && path.endsWith("/presets"))
        return toBinary(
          PresetsReplySchema,
          create(PresetsReplySchema, {
            presets: rw ? [{ name: "dev", source: "user", rw, profile: [".claude"] }] : [],
          }),
        );
      return toBinary(AckSchema, create(AckSchema, { ok: true }));
    },
    async connect(): Promise<DaemonSocket> {
      return { send() {}, close() {} };
    },
  };
  const hub = new Hub(transport, { setTimeout: () => 0, clearTimeout: () => {} });
  hub.start();
  await tick();
  const catalog = createLaunchCatalog(hub);
  catalog.presets.retain();
  await tick();
  rw = ["a", "b"];
  await savePresetChanges(catalog, { kind: "sandbox_presets", ...sandboxPresetForm }, "dev", {
    description: "edited",
  });
  const sent = puts[0]?.definition;
  expect(sent?.case).toBe("sandbox");
  expect(sent?.value).toMatchObject({ description: "edited", rw: ["a", "b"], profile: [".claude"] });

  rw = null;
  await expect(
    savePresetChanges(catalog, { kind: "sandbox_presets", ...sandboxPresetForm }, "dev", { description: "x" }),
  ).rejects.toThrow("removed on the daemon");
  expect(puts).toHaveLength(1);
  hub.stop();
});

it("knows when any settings form holds unsaved edits, so the page does not reload over them", () => {
  const settings = new DaemonSettings(fakeHub().hub);
  const draft = settings.draft("general");
  settings.draft("code").load({ codeLineNumbers: "true" });
  draft.load({ pager: "auto" });
  expect(settings.unsaved()).toBe(false);
  draft.edit("pager", "less");
  expect(settings.unsaved()).toBe(true);
  draft.edit("pager", "auto");
  expect(settings.unsaved()).toBe(false);
});

it("reads a sandbox switch the config does not name as off, so toggling it back is no edit", async () => {
  const { switchFields } = await import("../src/views/settings/pages/sandboxAccess");
  const fields = switchFields([create(SandboxSwitchSchema, { id: "ssh", label: "SSH" })]);
  const draft = new Draft();
  draft.load(configFields(create(ConfigSchema, {}), fields));
  draft.edit("defaults.allow.ssh", "true");
  expect(draft.changes()).toEqual({ "defaults.allow.ssh": "true" });
  draft.edit("defaults.allow.ssh", "false");
  expect(draft.changes()).toEqual({});
  const on = create(ConfigSchema, { defaults: { allow: { ssh: true } } });
  expect(configFields(on, fields)).toEqual({ "defaults.allow.ssh": "true" });
});

it("lists usage windows a poll discovered once, without the account they were seen for", async () => {
  const { usageRows } = await import("../src/views/settings/pages/usage");
  const reply = create(ConfigResultSchema, {
    metadata: { usageCatalog: [{ key: "claude_week", label: "Claude weekly", defaultPoll: true }] },
    values: { daemon: { usageItems: { claude_week_opus: { poll: true }, claude_old: {}, other_week: {} } } },
  });
  const snapshot = create(UsageSnapshotSchema, {
    catalog: [
      { key: "claude_week", label: "Claude weekly · work" },
      { key: "claude_week_opus", label: "Claude Opus weekly · work" },
      { key: "claude_week_opus~home", label: "Claude Opus weekly · home" },
      { key: "claude_week_sonnet~home", label: "Claude Sonnet weekly · home" },
    ],
  });
  expect(usageRows(reply, snapshot)).toEqual([
    { key: "claude_week", label: "Claude weekly", defaultPoll: true },
    { key: "claude_week_opus", label: "Claude Opus weekly", defaultPoll: false },
    { key: "claude_week_sonnet", label: "Claude Sonnet weekly", defaultPoll: false },
    { key: "claude_old", label: "claude_old", defaultPoll: false },
  ]);
  expect(usageRows(null, null)).toEqual([]);
});
