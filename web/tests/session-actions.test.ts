import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import type { AppContext } from "../src/app/context";
import { type SessionView, SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import { sessionCommands, sessionMenuItems } from "../src/views/agents/sessionActions";

const app = { services: { sessions: { busy: () => false } } } as unknown as AppContext;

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
  it("offers Remove on Delete for stopped workers and errands, as the mod's grid did", () => {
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

  it("offers an enabled Remove in the row menu for a running agent; the daemon reports the refusal", () => {
    const remove = sessionMenuItems(app, session({ alive: true })).find(({ label }) => label === "Remove");
    expect(remove).toBeDefined();
    expect(remove?.disabled).toBeFalsy();
  });
});
