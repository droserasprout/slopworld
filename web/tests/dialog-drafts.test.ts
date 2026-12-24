import { create } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import {
  AgentTemplateSchema,
  CommandPresetSchema,
  ProjectCheckSchema,
  ProjectFinishGateSchema,
  ProjectLandSchema,
  SandboxPresetSchema,
  SessionViewSchema,
} from "../src/protocol/gen/slopworld_pb";
import { call } from "../src/protocol/rpc";
import { copyName } from "../src/ui/kit/copyName";
import {
  errandDraft,
  launchCommand,
  limitText,
  parseDns,
  parseLimits,
  sandboxChoices,
  sandboxDependencies,
  templateRequest,
  templateSettings,
} from "../src/views/agents/sessionDraft";
import { workerRequest } from "../src/views/agents/workerDraft";
import { libraryRequest } from "../src/views/library/libraryDraft";
import {
  draftChecks,
  draftGates,
  gatesRequest,
  isPrimaryMount,
  projectRequest,
  temporaryPath,
} from "../src/views/projects/projectDraft";

describe("agent and template drafts", () => {
  it("accepts absent limits and rejects malformed or out-of-range input", () => {
    const empty = limitText(undefined);
    expect(parseLimits(empty)).toBeUndefined();
    expect(parseLimits({ ...empty, cpuPct: " 100 ", pids: "4294967295" })).toEqual({ cpuPct: 100, pids: 4294967295 });
    for (const pids of ["0", "1.5", "2e4", "-1", "4294967296"]) {
      expect(() => parseLimits({ ...empty, pids })).toThrow("positive whole numbers");
    }
  });

  it("validates and normalizes the editable DNS list", () => {
    expect(parseDns(" 1.1.1.1; 8.8.8.8 ")).toEqual(["1.1.1.1", "8.8.8.8"]);
    expect(() => parseDns("")).toThrow("at least one");
    expect(() => parseDns("1.1.1.1, 8.8.8.8, 9.9.9.9")).toThrow("at most two");
    expect(() => parseDns("1.2.3.256")).toThrow("IPv4 address");
    expect(() => parseDns("224.0.0.1")).toThrow("unicast");
    expect(() => parseDns("1.1.1.1 1.1.1.1")).toThrow("unique");
  });

  it("preserves explicit false and inherited flags in the portable request", () => {
    const template = create(AgentTemplateSchema, {
      name: "port",
      version: 6n,
      defaults: { autostart: false, persistentTmp: true },
    });
    const settings = templateSettings(template);
    expect(settings).toMatchObject({ autostart: false, persistentTmp: true, autoResume: undefined });
    const body = templateRequest(
      { ...settings, name: " port ", project: "local", worktree: "checkout" },
      "description",
      template.version,
      undefined,
      [],
    );
    expect(body).toMatchObject({ name: "port", version: 6n, description: "description" });
    expect(body.defaults).toMatchObject({ autostart: false, persistentTmp: true, autoResume: undefined });
    expect(body.defaults).not.toHaveProperty("project");
    expect(body.defaults).not.toHaveProperty("worktree");
  });

  it("round-trips a template's access switches and app profile", () => {
    const template = create(AgentTemplateSchema, {
      name: "port",
      version: 2n,
      defaults: { allow: { ssh: true, containers: false }, profile: "work" },
    });
    const settings = templateSettings(template);
    expect(settings).toMatchObject({ allow: { ssh: true, containers: false }, profile: "work" });
    const body = templateRequest({ ...settings, name: "port" }, "", template.version, undefined, []);
    expect(body.defaults).toMatchObject({ allow: { ssh: true, containers: false }, profile: "work" });
    // Saved and reopened: what was stored comes back unchanged.
    const reopened = templateSettings(create(AgentTemplateSchema, { name: "port", defaults: body.defaults }));
    expect(reopened).toMatchObject({ allow: { ssh: true, containers: false }, profile: "work" });

    // A template without them sends none.
    const plain = templateRequest(
      templateSettings(create(AgentTemplateSchema, { name: "plain" })),
      "",
      0n,
      undefined,
      [],
    );
    expect(plain.defaults?.allow).toEqual({});
    expect(plain.defaults?.profile).toBeUndefined();
  });

  it("keeps preset names only and flattens the launch command line for display", () => {
    const launch = launchCommand(
      create(CommandPresetSchema, {
        name: "agent",
        cmd: "agent-cli",
        launchCmd: "agent-cli --fast",
        sandbox: ["command"],
        settingsFlag: "--settings",
        features: [{ name: "fast", args: "--fast" }],
      }),
    );
    const definitions = [
      create(SandboxPresetSchema, { name: "extra", requires: ["shared"] }),
      create(SandboxPresetSchema, { name: "command", requires: ["shared"] }),
      create(SandboxPresetSchema, { name: "shared", requires: ["extra"] }),
    ];
    expect([...sandboxDependencies(["extra", "command"], definitions)]).toEqual(["shared", "extra"]);
    expect(launch).toMatchObject({ name: "agent", cmd: "agent-cli --fast", features: [] });
    expect(launch.settingsFlag).toBeUndefined();
    const request = templateRequest({ command: launch.name, sandbox: ["extra"] }, "", 0n, launch, definitions);
    expect(request.defaults?.command).toBe("agent");
    expect(request.defaults?.sandbox).toEqual(["extra"]);
    expect(() => templateRequest({ sandbox: ["missing"] }, "", 0n, undefined, definitions)).toThrow(
      "Unknown sandbox preset: missing",
    );
  });

  it("groups sandbox presets by where they come from and offers only custom ones", () => {
    const catalog = [
      create(SandboxPresetSchema, { name: "global", source: "system", tmux: true }),
      create(SandboxPresetSchema, { name: "command", source: "system", requires: ["shared"] }),
      create(SandboxPresetSchema, { name: "shared", source: "system" }),
      create(SandboxPresetSchema, { name: "network", source: "system" }),
      create(SandboxPresetSchema, { name: "cache", source: "user", description: "Build cache" }),
      create(SandboxPresetSchema, { name: "secrets", source: "user", warningLevel: "sensitive" }),
    ];
    const { choices, warnings } = sandboxChoices({
      selected: ["secrets", "gone"],
      inherited: ["command"],
      catalog,
      switchOwned: new Set(["network"]),
      template: false,
    });
    expect(choices.map(({ key, group, on, locked }) => [key, group, on, !!locked])).toEqual([
      ["command", "From command", true, true],
      ["shared", "Required by selected presets", true, true],
      ["gone", "Added by this agent", true, false],
      ["secrets", "Added by this agent", true, false],
      ["cache", "Available additions", false, false],
    ]);
    expect(choices.find((choice) => choice.key === "gone")).toMatchObject({ label: "gone (missing)", warn: true });
    expect(choices.find((choice) => choice.key === "cache")).toMatchObject({ tip: "Build cache", warn: false });
    expect(warnings).toEqual([
      "Sensitive access via secrets: Access declared by this preset.",
      "Host control via global: Can control host terminals through the daemon's tmux socket.",
    ]);
    const owned = sandboxChoices({
      selected: ["network"],
      inherited: [],
      catalog,
      switchOwned: new Set(["network"]),
      template: true,
    }).choices.find((choice) => choice.key === "network");
    expect(owned).toMatchObject({ label: "network (ignored: use the Access switches)", group: "Added by template" });
  });

  it("copies an errand's launch settings, as it has no saved config to load", () => {
    const errand = create(SessionViewSchema, {
      name: "errand",
      project: "web",
      worktree: "fix",
      ephemeral: true,
      launch: { command: "agent", args: "--fast", sandbox: ["cache"], autostart: true, initialPrompt: "Go" },
    });
    expect(errandDraft(errand)).toMatchObject({
      project: "web",
      worktree: "fix",
      command: "agent",
      args: "--fast",
      sandbox: ["cache"],
      autostart: true,
      initialPrompt: "Go",
    });
    expect(errandDraft(errand).name).toBeUndefined();
  });
});

describe("project drafts", () => {
  it("keeps the primary mount attached to the directory, including existing aliases", () => {
    const alias = { from: "/home/agent/work//", to: "./", mode: "ro" };
    expect(isPrimaryMount({ dir: "~/work", expandedDir: "/home/agent/work" }, alias)).toBe(true);
    const fields = {
      name: " work ",
      dir: "/home/agent/new",
      temp: false,
      worktreeRoot: "/checkouts",
      instructions: "Speak plainly.",
    };
    const primary = { from: fields.dir, to: fields.dir, mode: "ro" };
    const cache = { from: "", to: ".cache", mode: "cache" };
    expect(projectRequest(fields, primary, [cache])).toEqual({
      ...fields,
      name: "work",
      mounts: [primary, cache],
      checks: [],
    });
    expect(projectRequest(fields, { ...primary, mode: "rw" }, [cache]).mounts).toEqual([cache]);
    // A save replaces the project, so the saved checks ride along with other edits.
    const check = create(ProjectCheckSchema, { name: "client", command: "just client-test", paths: ["web/"] });
    const saved = projectRequest(fields, primary, [cache], {
      checks: [check],
      land: create(ProjectLandSchema, { requireChecks: false, requireSigned: true }),
      finishGate: create(ProjectFinishGateSchema, { enabled: true, retries: 1 }),
    });
    expect(saved.checks).toEqual([
      { name: "client", command: "just client-test", paths: ["web/"], timeoutS: undefined, network: undefined },
    ]);
    expect(saved.land).toEqual({ requireChecks: false, requireSigned: true });
    expect(saved.finishGate).toEqual({ enabled: true, retries: 1 });
  });

  it("edits checks and gates as typed and checks them as the daemon will", () => {
    const check = create(ProjectCheckSchema, {
      name: "client",
      command: "just client-test",
      paths: ["web/", "shared/"],
    });
    const rows = draftChecks({ checks: [check] });
    expect(rows).toEqual([
      { name: "client", command: "just client-test", paths: "web/ shared/", timeout: "1800", network: false },
    ]);
    const gates = draftGates(undefined);
    expect(gates).toEqual({
      requireChecks: true,
      requireSigned: false,
      finishGate: false,
      retries: "2",
    });
    const edited = gatesRequest([{ ...rows[0]!, paths: "web/, docs/", timeout: "60" }], {
      ...gates,
      finishGate: true,
      retries: "0",
    });
    expect(edited.checks).toEqual([
      { name: "client", command: "just client-test", paths: ["web/", "docs/"], timeoutS: 60n, network: false },
    ]);
    expect(edited.finishGate).toEqual({ enabled: true, retries: 0 });
    expect(edited.land).toEqual({ requireChecks: true, requireSigned: false });
    const bad =
      (patch: object, gatePatch: object = {}) =>
      () =>
        gatesRequest([{ ...rows[0]!, ...patch }], { ...gates, ...gatePatch });
    expect(bad({ name: "two words" })).toThrow("letters, digits");
    expect(bad({ command: " " })).toThrow("has no command");
    expect(bad({ timeout: "0" })).toThrow("from 1 to 86400");
    expect(bad({ timeout: "1.5" })).toThrow("whole number");
    expect(bad({}, { retries: "11" })).toThrow("from 0 to 10");
    expect(() => gatesRequest([rows[0]!, rows[0]!], gates)).toThrow("Two checks are named client.");
  });

  it("sends the instructions with every save and checks them as the daemon will", () => {
    const fields = { name: "work", dir: "/work", temp: false, worktreeRoot: "", instructions: "" };
    const save = (instructions: string) => projectRequest({ ...fields, instructions }, undefined, []).instructions;
    // An omitted text would clear the saved one just like an empty one, so none is ever omitted.
    expect(save("")).toBe("");
    expect(save("One.\n\tTwo.")).toBe("One.\n\tTwo.");
    // The daemon counts characters, not UTF-16 units.
    expect(save("🦀".repeat(2000))).toHaveLength(4000);
    expect(() => save("é".repeat(2001))).toThrow("Instructions: 2001 characters; at most 2000 are allowed.");
    expect(() => save("a\u001b[2K")).toThrow("control characters");
  });

  it("rejects stale temporary paths and validates mounts even when General is selected", () => {
    const preview = { name: "old", dir: "/tmp/old" };
    expect(temporaryPath(" old ", preview)).toBe("/tmp/old");
    const fields = {
      name: "new",
      dir: temporaryPath("new", preview),
      temp: true,
      worktreeRoot: "",
      instructions: "",
    };
    expect(() => projectRequest(fields, undefined, [])).toThrow("temporary directory");
    expect(() =>
      projectRequest({ ...fields, dir: "/tmp/new" }, undefined, [{ from: "/repo", to: "", mode: "ro" }]),
    ).toThrow("destination");
  });
});

describe("Library drafts", () => {
  it("keeps the workspace of a temporary errand and drops stale execution options from reusable text", () => {
    const prompt = { name: " review ", kind: "prompt", link: "temp", project: "context", text: "Review this." };
    const errand = libraryRequest({ ...prompt, agentTemplate: "reviewer" });
    expect(errand).toMatchObject({ name: "review", project: "context", link: "temp", agentTemplate: "reviewer" });
    expect(libraryRequest({ ...prompt, command: "unused" })).toEqual({
      name: "review",
      kind: "prompt",
      link: "ask",
      text: "Review this.",
    });
    expect(() => libraryRequest({ name: "file", kind: "fa", command: " " })).toThrow("file action command");
  });
});

it("suggests the first free sequential copy name", () => {
  expect(copyName("agent-2", ["agent", "agent-2", "agent-3"], "agent")).toBe("agent-4");
  expect(copyName("agent2", [], "agent")).toBe("agent2-2");
});

it("passes the selected caller to both worker launch and base preview through the existing transport", async () => {
  const http = vi.fn(async () => new Uint8Array());
  const transport = { kind: "browser" as const, http, connect: vi.fn() };
  await call(transport, "worktreePreview", "POST", { caller: "reviewer", body: { project: "source" } });
  await call(transport, "workers", "POST", { caller: "reviewer", body: { project: "source", base: "resolved" } });
  expect(http).toHaveBeenNthCalledWith(
    1,
    "POST",
    "/api/worktrees/preview",
    expect.any(Uint8Array),
    undefined,
    "reviewer",
    undefined,
  );
  expect(http).toHaveBeenNthCalledWith(
    2,
    "POST",
    "/api/workers",
    expect.any(Uint8Array),
    undefined,
    "reviewer",
    undefined,
  );
});

it("uses the resolved commit only when a new worker checkout is selected", () => {
  const draft = {
    name: " helper ",
    project: "source",
    worktree: "@new",
    worktreeName: " branch ",
    commit: "resolved-commit",
    template: "reviewer",
    body: " review ",
    durable: false,
  };
  expect(workerRequest(draft)).toEqual({
    name: "helper",
    project: "source",
    worktree: undefined,
    newWorktree: true,
    worktreeName: "branch",
    base: "resolved-commit",
    template: "reviewer",
    body: "review",
    durable: false,
  });
  expect(workerRequest({ ...draft, worktree: "existing" })).toMatchObject({
    worktree: "existing",
    newWorktree: false,
    worktreeName: undefined,
    base: undefined,
  });
  expect(() => workerRequest({ ...draft, commit: "" })).toThrow("Resolve");
});
