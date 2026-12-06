import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";
import { type SessionView, SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import { closeEndedTerminals } from "../src/views/terminal/endedSessions";
import { groups } from "../src/workspace/layout";
import { Workspace } from "../src/workspace/workspace";

const session = (name: string, id = `id-${name}`): SessionView => create(SessionViewSchema, { name, id });

function setup(initial: SessionView[] = []) {
  const sessions = new Value<readonly SessionView[]>(initial);
  const connectedListeners = new Set<() => void>();
  const hub = {
    sessions,
    sessionsKnown: new Value(true),
    connected: true,
    onConnected: (listener: () => void) => {
      connectedListeners.add(listener);
      return () => connectedListeners.delete(listener);
    },
  };
  const workspace = new Workspace(() => true);
  const app = { hub, workspace } as unknown as AppContext;
  const stop = closeEndedTerminals(app);
  const connect = () => {
    for (const listener of connectedListeners) listener();
  };
  const shown = () =>
    groups(workspace.layout.get() ?? { kind: "group", id: "", panes: [], active: "" }).flatMap((g) =>
      g.panes.map((p) => p.props.session),
    );
  return { hub, sessions, workspace, connect, shown, stop };
}

describe("ended terminal panes", () => {
  it("closes a plain terminal pane when its session leaves the catalog", () => {
    const { sessions, workspace, shown } = setup([session("a"), session("b")]);
    workspace.open("terminal", { session: "a" });
    workspace.open("terminal", { session: "b" });
    sessions.set([session("b")]);
    expect(shown()).toEqual(["b"]);
  });

  it("keeps a pane opened before its session is first listed", () => {
    const { sessions, workspace, shown } = setup([session("a")]);
    workspace.open("terminal", { session: "new" });
    sessions.set([session("a", "id-a2")]);
    expect(shown()).toEqual(["new"]);
    sessions.set([session("a"), session("new")]);
    sessions.set([session("a")]);
    expect(shown()).toEqual([]);
  });

  it("closes restored panes the first catalog after a connect does not list", () => {
    const { sessions, workspace, connect, shown } = setup();
    workspace.open("terminal", { session: "gone" });
    workspace.open("terminal", { session: "kept" });
    connect();
    sessions.set([session("kept")]);
    expect(shown()).toEqual(["kept"]);
  });

  it("ignores the empty catalog of a disconnect", () => {
    const { hub, sessions, workspace, shown } = setup([session("a")]);
    workspace.open("terminal", { session: "a" });
    hub.connected = false;
    sessions.set([]);
    expect(shown()).toEqual(["a"]);
  });

  it("keeps panes through an endpoint switch while the new daemon still lists their sessions", () => {
    const { hub, sessions, workspace, connect, shown } = setup([session("a"), session("b")]);
    workspace.open("terminal", { session: "a" });
    workspace.open("terminal", { session: "b" });
    // The hub forgets the old daemon's catalog before the new one's first arrives.
    hub.sessionsKnown.set(false);
    sessions.set([]);
    expect(shown()).toEqual(["a", "b"]);
    connect();
    sessions.set([session("a")]);
    hub.sessionsKnown.set(true);
    expect(shown()).toEqual(["a"]);
  });

  it("leaves a renamed session's pane for the editor handoff to retarget", () => {
    const { sessions, workspace, shown } = setup([session("old", "stable")]);
    workspace.open("terminal", { session: "old" });
    sessions.set([session("new", "stable")]);
    expect(shown()).toEqual(["old"]);
  });

  it("stops watching once disposed", () => {
    const { sessions, workspace, shown, stop } = setup([session("a")]);
    workspace.open("terminal", { session: "a" });
    stop();
    sessions.set([]);
    expect(shown()).toEqual(["a"]);
  });
});
