import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  AgentTemplateSchema,
  CommandPresetSchema,
  type LibraryItem,
  LibraryItemSchema,
  ProjectSchema,
  SandboxPresetSchema,
  WorktreeSchema,
} from "../src/protocol/gen/slopworld_pb";
import { FilterSelection } from "../src/sidebar/filterSelection";
import {
  buildSections,
  CATEGORY,
  firstLine,
  type LibraryInputs,
  NO_PROJECT,
  projectFilterLabel,
  projectSummary,
  rowDetails,
  runnable,
} from "../src/sidebar/library/libraryModel";

type ItemInit = Parameters<typeof create<typeof LibraryItemSchema>>[1];
const item = (init: ItemInit): LibraryItem => create(LibraryItemSchema, { kind: "prompt", ...init });
const stamp = (seconds: bigint) => `@${seconds}`;

function inputs(extra: Partial<LibraryInputs> = {}): LibraryInputs {
  return {
    items: [
      item({ name: "zeta", text: "say hi" }),
      item({ name: "Alpha", text: "first\nsecond", project: "web" }),
      item({ name: "build", kind: "shell", text: "make" }),
      item({ name: "open", kind: "fa", command: "xdg-open {{ absolute_path }}", mode: "show_result" }),
      item({
        name: "nightly",
        kind: "timer",
        timer: {
          enabled: true,
          trigger: "calendar",
          schedule: "* 02:00",
          timezone: "UTC",
          action: "shell",
          shell: "make",
        },
      }),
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
      CATEGORY.timers,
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
    expect(buildSections(inputs({ kind: CATEGORY.timers })).map(({ key }) => key)).toEqual([CATEGORY.timers]);
  });

  it("applies the Library's own project filter to project entries only", () => {
    const filter = new FilterSelection<string>();
    filter.toggle("web", ["api", "web", NO_PROJECT]);
    const sections = buildSections(inputs({ projectFilter: filter }));
    expect(sections.find(({ key }) => key === CATEGORY.prompts)!.rows.map(({ label }) => label)).toEqual(["zeta"]);
    expect(sections.find(({ key }) => key === CATEGORY.projects)!.rows.map(({ label }) => label)).toEqual(["api"]);
    expect(sections.some(({ key }) => key === CATEGORY.worktrees)).toBe(false);
    expect(projectFilterLabel(filter)).toBe("2 projects");
  });
});

describe("library details", () => {
  it("labels buttons by what the entry can do", () => {
    const prompt = rowDetails({ kind: "item", item: item({ name: "p", text: "hello\nworld" }) }, stamp);
    expect([prompt.primary, prompt.secondary, prompt.lines.at(-1)]).toEqual(["Edit", "Copy text", "hello ..."]);
    const ask = rowDetails({ kind: "item", item: item({ name: "a", host: true, link: "ask" }) }, stamp);
    expect([ask.primary, ask.secondary]).toEqual(["Choose a project", "Edit"]);
    expect(ask.lines).toContain("Runs with: Host");
    const fa = rowDetails(
      { kind: "item", item: item({ name: "f", kind: "fa", command: "x", mode: "show_result" }) },
      stamp,
    );
    expect([fa.primary, fa.secondary, fa.lines[2]]).toEqual(["Edit", undefined, "Host · Show result"]);
    const timer = rowDetails({ kind: "item", item: inputs().items[4]! }, stamp);
    expect(timer.primary).toBe("Run now");
    expect(timer.lines.slice(2, 4)).toEqual(["Enabled · Calendar · * 02:00 UTC", "Shell script: make"]);
    const preset = rowDetails({ kind: "sandbox", preset: inputs().sandboxPresets[0]! }, stamp);
    expect([preset.secondary, preset.more, preset.lines.at(-1)]).toEqual([
      "Remove",
      false,
      "Provides: SlopWorld tmux socket",
    ]);
  });

  it("knows runnable entries and project summaries", () => {
    expect(runnable(item({ kind: "shell" }))).toBe(true);
    expect(runnable(item({ agentTemplate: "codex" }))).toBe(true);
    expect(runnable(item({}))).toBe(false);
    expect(runnable(item({ kind: "timer", host: true }))).toBe(false);
    expect(projectSummary(inputs().projects[0]!.project)).toBe("1 shared mounts");
    expect(projectSummary(create(ProjectSchema, { dir: "/x", temp: true }))).toBe("temporary, no extra mounts");
    expect(firstLine("a\r\nb")).toBe("a ...");
  });
});
