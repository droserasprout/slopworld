import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import type { AppContext } from "../src/app/context";
import { type SessionView, SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import { sessionCommands, sessionMenuItems } from "../src/views/agents/sessionActions";

const KEYS: Record<string, string> = {
  terminal: "T",
  toggle: "S",
  resume: "R",
  edit: "E",
  label: "L",
  remove: "Delete",
};
const app = {
  services: { sessions: { busy: () => false } },
  commands: { keysFor: (id: string) => [KEYS[id.replace("agent.key.", "")]].filter(Boolean) },
} as unknown as AppContext;

function session(init: { alive?: boolean; ephemeral?: boolean; worker?: boolean; host?: boolean }): SessionView {
  return create(SessionViewSchema, {
    name: "s",
    project: "p",
    host: init.host ?? false,
    ephemeral: init.ephemeral ?? false,
    launch: { agent: init.host ? "" : "claude" },
    runtime: { alive: init.alive ?? false },
    worker: init.worker ? { enabled: true, parent: "lead" } : undefined,
  });
}

const ids = (s: SessionView) => sessionCommands(app, s).map(({ id }) => id);

describe("session actions", () => {
  it("offers Remove on Delete for stopped workers and errands", () => {
    for (const stopped of [session({ ephemeral: true, worker: true }), session({ ephemeral: true })]) {
      const remove = sessionCommands(app, stopped).find(({ id }) => id === "remove");
      expect(remove?.key).toBe("Delete");
      expect(remove?.disabled).toBe(false);
    }
  });

  it("keeps Remove disabled in the grid while an agent runs", () => {
    expect(sessionCommands(app, session({ alive: true })).find(({ id }) => id === "remove")?.disabled).toBe(true);
  });

  it("leaves Edit out of the grid for workers but keeps it in the row menu", () => {
    const worker = session({ worker: true });
    expect(ids(worker)).not.toContain("edit");
    expect(ids(session({}))).toContain("edit");
    expect(sessionMenuItems(app, worker).map(({ label }) => label)).toContain("Edit");
  });

  it("groups the row menu: what opens it, its settings, then Stop and Remove in red", () => {
    const items = sessionMenuItems(app, session({ alive: true }));
    const groups: string[][] = [[]];
    for (const item of items) item.separator ? groups.push([]) : groups.at(-1)!.push(item.label);
    expect(groups).toEqual([
      ["Terminal", "Spawn worker", "Shell"],
      ["Edit label", "Edit", "Duplicate", "Storage"],
      ["Stop", "Remove"],
    ]);
    expect(items.filter(({ danger }) => danger).map(({ label }) => label)).toEqual(["Stop", "Remove"]);
  });

  it("shows only the list's keys that act on the row now", () => {
    const keys = (s: SessionView) =>
      Object.fromEntries(sessionMenuItems(app, s).flatMap(({ label, chord }) => (chord ? [[label, chord]] : [])));
    // Delete refuses a running agent, and D is unbound here.
    expect(keys(session({ alive: true }))).toEqual({ Terminal: "T", "Edit label": "L", Edit: "E", Stop: "S" });
    expect(keys(session({}))).toEqual({ Start: "S", "Edit label": "L", Edit: "E", Remove: "Delete" });
    // The list's E does not edit a worker; its menu does.
    expect(keys(session({ alive: true, worker: true }))).not.toHaveProperty("Edit");
  });

  it("offers an enabled Remove in the row menu for a running agent; the daemon reports the refusal", () => {
    const remove = sessionMenuItems(app, session({ alive: true })).find(({ label }) => label === "Remove");
    expect(remove).toBeDefined();
    expect(remove?.disabled).toBeFalsy();
  });
});
