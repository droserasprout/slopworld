import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";
import { SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import { agentTree } from "../src/sidebar/tree/policy";
import {
  creationEntriesHere,
  homeEntries,
  inScope,
  parseQuery,
  SCOPES,
  sessionEntries,
} from "../src/ui/paletteEntries";

type SessionInit = Exclude<MessageInitShape<typeof SessionViewSchema>, { $typeName: string }>;
const agent = (name: string, init: SessionInit = {}) =>
  create(SessionViewSchema, {
    name,
    project: "p",
    launch: { agent: "claude", permissions: { spawn: "project" } },
    runtime: { alive: true, state: "idle" },
    ...init,
  });

function setup(focused?: string) {
  const sessions = [agent("lead"), agent("docs"), agent("hidden", { project: "q" })];
  const run = vi.fn();
  const app = {
    hub: {
      sessions: new Value(sessions),
      health: new Value(null),
      listedTitles: new Value(new Map([["docs", "Rewrite the overview"]])),
    },
    commands: { run, keysFor: () => [] },
    workspace: { focusedPane: () => (focused ? { id: "1", view: "terminal", props: { session: focused } } : null) },
    sidebar: {
      focusedSession: () => focused,
      sessionOrder: () => ["docs", "lead"],
      agentTree: new Value(agentTree({ sessions, projects: [], needsYou: new Set(["docs"]) })),
    },
    services: {
      preferences: { layers: new Value({ device: {}, shared: {} }) },
      sessions: { find: (name: string) => sessions.find((each) => each.name === name), busy: () => false },
      projects: {
        catalog: { value: new Value([{ project: { name: "p", dir: "/p" } }, { project: { name: "q", dir: "/q" } }]) },
        projectVisibility: () => () => true,
      },
      launchCatalog: { templates: { value: new Value(["a", "b", "c", "d"].map((name) => ({ name }))) } },
    },
  };
  return { app: app as unknown as AppContext, run };
}

describe("palette scopes", () => {
  it("are picked by the first character and keep the rest as the filter", () => {
    expect(SCOPES.map(({ prefix }) => prefix)).toEqual(["", "@", "+", ">", "/"]);
    expect(parseQuery("  > zoom in ")).toMatchObject({ scope: { id: "commands" }, filter: "zoom in" });
    expect(parseQuery("lead")).toMatchObject({ scope: { id: "all" }, filter: "lead" });
    // Only the first character counts.
    expect(parseQuery("a@b")).toMatchObject({ scope: { id: "all" }, filter: "a@b" });
    const [all, agents] = SCOPES;
    expect(inScope(">lead", agents!)).toBe("@lead");
    expect(inScope("@lead", all!)).toBe("lead");
  });
});

describe("palette entries", () => {
  it("lists sessions in the agent list's order, then those it hides", () => {
    const entries = sessionEntries(setup().app);
    expect(entries.map(({ label, group }) => `${group}/${label}`)).toEqual(["p/docs", "p/lead", "q/hidden"]);
    expect(entries[0]!.detail).toBe("Rewrite the overview");
  });

  it("the home leads with the focused session, then who waits, what to create and where to go", () => {
    const { app, run } = setup("lead");
    const { first, last } = homeEntries(app, false);
    const groups = [...new Set([...first, ...last].map(({ group }) => group))];
    expect(groups).toEqual(["lead", "Needs you", "New in p", "Go to"]);
    const labels = (group: string) => first.filter((each) => each.group === group).map(({ label }) => label);
    expect(labels("lead")).toEqual(["Spawn worker", "Shell", "Edit label", "Edit", "Stop"]);
    expect(labels("Needs you")).toEqual(["docs"]);
    expect(labels("New in p")).toEqual(["Agent", "Worker", "Host shell"]);
    last.find(({ label }) => label === "Board")!.run!();
    expect(run).toHaveBeenCalledWith("board.toggle");
  });

  it("the home on a phone goes to what its bar lacks", () => {
    const { first, last } = homeEntries(setup().app, true);
    expect(first[0]!.group).toBe("Needs you");
    expect(last.map(({ label }) => label)).toEqual(["Code", "Library", "Tasks", "Usage", "Jukebox", "Settings"]);
  });

  it("keeps the templates a level below Agent, but for a search", () => {
    const { app } = setup();
    const labels = (agents?: boolean) => creationEntriesHere(app, agents).map(({ label }) => label);
    expect(labels()).toContain("Agent");
    expect(labels()).not.toContain("a");
    expect(labels(true)).toEqual(expect.arrayContaining(["Agent", "a", "d", "Custom…"]));
  });

  it("creates in another project from a nested level", () => {
    const { app } = setup();
    const elsewhere = creationEntriesHere(app).at(-1)!;
    const [, q] = elsewhere.children!();
    expect(q!.label).toBe("q");
    expect(q!.children!().map(({ label }) => label)).toContain("Host shell");
  });
});
