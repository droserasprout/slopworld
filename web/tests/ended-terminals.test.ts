import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";
import { type SessionView, SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import { Navigation } from "../src/sidebar/tree/model";
import { followTerminalSessions } from "../src/views/terminal/endedSessions";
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
  const sidebar = new Navigation();
  const app = { hub, workspace, sidebar } as unknown as AppContext;
  const stop = followTerminalSessions(app);
  const connect = () => {
    for (const listener of connectedListeners) listener();
  };
  const shown = () =>
    groups(workspace.layout.get() ?? { kind: "group", id: "", panes: [], active: "" }).flatMap((g) =>
      g.panes.map((p) => p.props.session),
    );
  return { hub, sessions, workspace, sidebar, connect, shown, stop };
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
    hub.sessionsKnown.set(false);
    sessions.set([]);
    expect(shown()).toEqual(["a", "b"]);
    connect();
    sessions.set([session("a")]);
    hub.sessionsKnown.set(true);
    expect(shown()).toEqual(["a"]);
  });

  it("moves a pane to its session's new name, whoever renamed it", () => {
    const { sessions, workspace, shown } = setup([session("old", "stable")]);
    workspace.open("terminal", { session: "old" });
    sessions.set([session("new", "stable")]);
    expect(shown()).toEqual(["new"]);
  });

  it("moves the sidebar's remembered sessions to their new names, also when two swap", () => {
    const { sessions, sidebar } = setup([session("a", "1"), session("b", "2")]);
    sidebar.remember("a", false);
    sidebar.remember("b", false);
    sessions.set([session("b", "1"), session("a", "2")]);
    expect([sidebar.previousSession(), sidebar.last(false)]).toEqual(["b", "a"]);
    // A removed session keeps its name; the sidebar checks that it exists.
    sessions.set([session("b", "1")]);
    expect(sidebar.last(false)).toBe("a");
  });

  it("follows a rename even when another session takes the old name later", () => {
    const { sessions, workspace, shown } = setup([session("old", "stable")]);
    workspace.open("terminal", { session: "old" });
    sessions.set([session("new", "stable")]);
    sessions.set([session("new", "stable"), session("old", "other")]);
    expect(shown()).toEqual(["new"]);
  });

  it("follows a rename made while this client was disconnected", () => {
    const { hub, sessions, workspace, connect, shown } = setup([session("old", "stable")]);
    workspace.open("terminal", { session: "old" });
    hub.connected = false;
    sessions.set([]);
    hub.connected = true;
    connect();
    sessions.set([session("new", "stable"), session("old", "other")]);
    expect(shown()).toEqual(["new"]);
  });

  it("stops watching once disposed", () => {
    const { sessions, workspace, shown, stop } = setup([session("a")]);
    workspace.open("terminal", { session: "a" });
    stop();
    sessions.set([]);
    expect(shown()).toEqual(["a"]);
  });
});
