import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  AgentTemplateSchema,
  CommandPresetSchema,
  type LibraryItem,
  LibraryItemSchema,
  ProjectSchema,
  SandboxPresetSchema,
  SandboxSwitchSchema,
  WorktreeSchema,
} from "../src/protocol/gen/slopworld_pb";
import { FilterSelection } from "../src/sidebar/filterSelection";
import { firstLine, rowDetails, rowTooltip, sharedMounts } from "../src/sidebar/library/libraryDetails";
import {
  buildSections,
  CATEGORY,
  type LibraryInputs,
  NO_PROJECT,
  projectFilterLabel,
  runnable,
} from "../src/sidebar/library/libraryModel";

type ItemInit = Parameters<typeof create<typeof LibraryItemSchema>>[1];
const item = (init: ItemInit): LibraryItem => create(LibraryItemSchema, { kind: "prompt", ...init });

function inputs(extra: Partial<LibraryInputs> = {}): LibraryInputs {
  return {
    items: [
      item({ name: "zeta", text: "say hi" }),
      item({ name: "Alpha", text: "first\nsecond", project: "web" }),
      item({ name: "build", kind: "shell", text: "make" }),
      item({ name: "open", kind: "fa", command: "xdg-open {{ absolute_path }}", mode: "show_result" }),
    ],
    templates: [create(AgentTemplateSchema, { name: "codex", description: "Coding agent" })],
    projects: [
      {
        project: create(ProjectSchema, {
          name: "web",
          dir: "/src/web",
          mounts: [
            { from: "/src/web", to: "/src/web" },
            { from: "/data", to: "/data" },
          ],
        }),
        worktrees: [
          create(WorktreeSchema, { id: "wt1", name: "feature", path: "/src/wt", branch: "feat" }),
          create(WorktreeSchema, { id: "main", path: "/src/web", branch: "main" }),
        ],
      },
      { project: create(ProjectSchema, { name: "api", dir: "/src/api" }), worktrees: [] },
    ],
    sandboxPresets: [
      create(SandboxPresetSchema, { name: "net", source: "user", requires: ["base"], tmux: true }),
      create(SandboxPresetSchema, { name: "base", source: "system" }),
    ],
    appPresets: [create(CommandPresetSchema, { name: "claude", source: "override", cmd: "claude" })],
    query: "",
    kind: "",
    projectFilter: new FilterSelection<string>(),
    ...extra,
  };
}

describe("library sections", () => {
  it("groups by type in section order and sorts entries ordinally", () => {
    const sections = buildSections(inputs());
    expect(sections.map(({ key }) => key)).toEqual([
      CATEGORY.templates,
      CATEGORY.prompts,
      CATEGORY.shell,
      CATEGORY.fileActions,
      CATEGORY.projects,
      CATEGORY.worktrees,
      CATEGORY.sandboxPresets,
      CATEGORY.appPresets,
    ]);
    // Ordinal: capitals first.
    expect(sections[1]!.rows.map(({ label }) => label)).toEqual(["Alpha", "zeta"]);
    expect(sections.find(({ key }) => key === CATEGORY.projects)!.rows.map(({ label }) => label)).toEqual([
      "api",
      "web",
    ]);
    expect(sections.find(({ key }) => key === CATEGORY.worktrees)!.rows.map(({ label }) => label)).toEqual([
      "web  ·  main",
      "web  ·  feature",
    ]);
    // System presets are left to Settings; overrides are marked.
    expect(sections.find(({ key }) => key === CATEGORY.sandboxPresets)!.rows.map(({ label }) => label)).toEqual([
      "net",
    ]);
    expect(sections.at(-1)!.rows[0]!.label).toBe("claude  (override)");
  });

  it("searches names and content, and filters by type", () => {
    expect(buildSections(inputs({ query: "SECOND" })).map(({ key }) => key)).toEqual([CATEGORY.prompts]);
    // A category name matches every catalog row in it.
    expect(buildSections(inputs({ query: "worktrees" })).map(({ key }) => key)).toEqual([CATEGORY.worktrees]);
    expect(buildSections(inputs({ kind: CATEGORY.shell })).map(({ key }) => key)).toEqual([CATEGORY.shell]);
  });

  it("applies the Library's own project filter to project entries only", () => {
    const filter = new FilterSelection<string>().toggle("web", ["api", "web", NO_PROJECT]);
    const sections = buildSections(inputs({ projectFilter: filter }));
    expect(sections.find(({ key }) => key === CATEGORY.prompts)!.rows.map(({ label }) => label)).toEqual(["zeta"]);
    expect(sections.find(({ key }) => key === CATEGORY.projects)!.rows.map(({ label }) => label)).toEqual(["api"]);
    expect(sections.some(({ key }) => key === CATEGORY.worktrees)).toBe(false);
    expect(projectFilterLabel(filter)).toBe("2 projects");
  });
});

describe("library details", () => {
  const fact = (details: ReturnType<typeof rowDetails>, label: string) =>
    details.facts.find((each) => each.label === label)?.values;

  it("labels buttons by what the entry can do", () => {
    const prompt = rowDetails({ kind: "item", item: item({ name: "p", text: "hello\nworld" }) });
    expect([prompt.primary, prompt.secondary]).toEqual(["Edit", undefined]);
    const ask = rowDetails({ kind: "item", item: item({ name: "a", host: true, link: "ask" }) });
    expect([ask.primary, ask.secondary]).toEqual(["Choose a project", "Edit"]);
    expect([fact(ask, "Runs in"), fact(ask, "Runs with")]).toEqual([["A project you choose"], ["Host"]]);
    const fa = rowDetails({ kind: "item", item: item({ name: "f", kind: "fa", command: "x", mode: "show_result" }) });
    expect([fa.primary, fa.secondary, fact(fa, "Afterwards")]).toEqual(["Edit", undefined, ["Show result"]]);
    const preset = rowDetails({ kind: "sandbox", preset: inputs().sandboxPresets[0]! });
    expect([preset.secondary, preset.more, fact(preset, "Exposes")]).toEqual([
      "Remove",
      false,
      ["SlopWorld tmux socket"],
    ]);
  });

  it("gives each entry's text whole, in its own syntax", () => {
    const prompt = rowDetails({ kind: "item", item: item({ name: "p", text: "hello\nworld" }) });
    expect(prompt.content).toEqual({ label: "Prompt", text: "hello\nworld", syntax: "markdown" });
    // A shell item's line is its text; its command overrides the shell.
    const shell = rowDetails({
      kind: "item",
      item: item({ name: "s", kind: "shell", host: true, text: "make", command: "zsh" }),
    });
    expect(shell.content).toEqual({ label: "Command", text: "make", syntax: "shell" });
    expect(fact(shell, "Shell")).toEqual(["zsh"]);
    const fa = rowDetails({ kind: "item", item: item({ name: "f", kind: "fa", command: "wc -l" }) });
    expect(fa.content).toEqual({ label: "Command", text: "wc -l", syntax: "shell" });
    expect(rowDetails({ kind: "item", item: item({ name: "e", text: " " }) }).content).toBeUndefined();
  });

  it("shows what a template launches with, and only what it sets", () => {
    const template = create(AgentTemplateSchema, {
      name: "review",
      description: "Reads diffs",
      defaults: {
        command: "codex",
        sandbox: ["git", "rust"],
        allow: { ssh: true, gpu: false },
        network: "private",
        limits: { memoryMb: 512 },
        workers: { enabled: true, allTemplates: true },
      },
    });
    const details = rowDetails({ kind: "template", template });
    expect(details.description).toBe("Reads diffs");
    expect(Object.fromEntries(details.facts.map(({ label, values }) => [label, values]))).toEqual({
      Command: ["codex"],
      "Sandbox presets": ["git", "rust"],
      "Access allowed": ["ssh"],
      "Access denied": ["gpu"],
      Network: ["Private network"],
      Limits: ["Memory (MiB): 512"],
      Permissions: ["Default"],
      Workers: ["Any template"],
    });
    const bare = rowDetails({ kind: "template", template: create(AgentTemplateSchema, { name: "bare" }) });
    expect(bare.facts).toEqual([
      { label: "Command", values: ["Daemon default"] },
      { label: "Permissions", values: ["Default"] },
    ]);
  });

  it("names every permission a template changes, its DNS servers and its workers' reach", () => {
    const template = create(AgentTemplateSchema, {
      name: "lead",
      defaults: {
        allow: { forges: true },
        dns: { mode: "servers", servers: ["9.9.9.9"] },
        // The daemon sends every scope, defaults included.
        permissions: {
          followup: "own_workers",
          cancel: "deny",
          terminal: "project_agents",
          lifecycle: "deny",
          delete: "own_workers",
          boardAccess: "admin",
          ownProjectBoard: true,
          visibleBoards: ["a", "b"],
          worktrees: true,
          land: true,
          flows: "project",
        },
        workers: { enabled: true, allTemplates: false, templates: ["review"], recursive: true },
      },
    });
    const switches = [create(SandboxSwitchSchema, { id: "forges", label: "GitHub and GitLab" })];
    const details = rowDetails({ kind: "template", template }, { presets: [], switches });
    expect(fact(details, "Permissions")).toEqual([
      "Board access: Admin",
      "Sees 2 other boards",
      "Cancel tasks: Deny",
      "Type in terminals: Project agents",
      "Delete agents: Own workers",
      "Manage worktrees",
      "Land worktrees (moves the base branch)",
      "Flows: Allow",
    ]);
    expect(fact(details, "Access allowed")).toEqual(["GitHub and GitLab"]);
    expect(fact(details, "DNS servers")).toEqual(["9.9.9.9"]);
    expect(fact(details, "Workers")).toEqual(["review", "Workers can spawn workers"]);
  });

  it("warns about a sandbox preset by its level, and by what it requires", () => {
    const docker = create(SandboxPresetSchema, {
      name: "docker",
      warningLevel: "host_control",
      rw: ["/run/docker.sock"],
    });
    const warning = (preset: typeof docker) =>
      rowDetails({ kind: "sandbox", preset }, { presets: [docker], switches: [] }).facts.find(
        ({ label }) => label === "Warning",
      );
    expect(warning(docker)).toEqual({
      label: "Warning",
      values: ["Host control via docker: Access declared by this preset."],
      tone: "host-control",
    });
    expect(warning(create(SandboxPresetSchema, { name: "dev", requires: ["docker"] }))?.tone).toBe("host-control");
    expect(warning(create(SandboxPresetSchema, { name: "calm", escapes: "note" }))).toBeUndefined();
  });

  it("lists shared mounts without the project directory", () => {
    expect(sharedMounts(inputs().projects[0]!.project)).toEqual(["/data"]);
    const project = create(ProjectSchema, {
      dir: "/x/",
      mounts: [
        { from: "/x", to: "" },
        { from: "/a", to: "/b", mode: "ro" },
        { from: "", to: "/x/target", mode: "cache" },
        { from: "", to: "/x/.env", mode: "hide" },
      ],
    });
    expect(sharedMounts(project)).toEqual(["/a → /b (read-only)", "/x/target (cache)", "/x/.env (hidden)"]);
  });

  it("knows runnable entries and cuts hover text to first lines", () => {
    expect(runnable(item({ kind: "shell" }))).toBe(true);
    expect(runnable(item({ agentTemplate: "codex" }))).toBe(true);
    expect(runnable(item({}))).toBe(false);
    expect(runnable(item({ kind: "timer", host: true }))).toBe(false);
    expect(firstLine("a\r\nb")).toBe("a ...");
    const row = buildSections(inputs({ kind: CATEGORY.prompts }))[0]!.rows[0]!;
    expect(rowTooltip(row)).toBe("Alpha\nPrompt\nProject: web\nfirst ...");
  });
});
