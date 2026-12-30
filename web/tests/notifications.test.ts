import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { bindNotifications, type NotificationHost } from "../src/app/notifications";
import { NotificationsService } from "../src/app/services/notifications";
import type { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";
import {
  AttentionSchema,
  type Notification,
  NotificationSchema,
  type SessionView,
  SessionViewSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { ClientPayload } from "../src/protocol/wire";
import { findPane, findView } from "../src/workspace/layout";
import { Workspace } from "../src/workspace/workspace";

const notices = vi.hoisted(() => [] as { text: string; tone: string; action?: { label: string; run: () => void } }[]);
vi.mock("../src/ui/kit/notice", () => ({
  showNotice: (text: string, tone: string, action?: { label: string; run: () => void }) =>
    notices.push({ text, tone, action }),
}));

function fakeHub(sessions: string[] = ["a", "b"]) {
  const listeners = new Map<string, Set<(value: unknown) => void>>();
  const connected = new Set<() => void>();
  const sent: ClientPayload[] = [];
  const hub = {
    endpointIdentity: new Value<number | undefined>(1),
    sessions: new Value<readonly SessionView[]>(sessions.map((name) => create(SessionViewSchema, { name }))),
    on(kind: string, listener: (value: unknown) => void) {
      if (!listeners.has(kind)) listeners.set(kind, new Set());
      listeners.get(kind)!.add(listener);
      return () => listeners.get(kind)!.delete(listener);
    },
    onConnected(listener: () => void) {
      connected.add(listener);
      return () => connected.delete(listener);
    },
    send(payload: ClientPayload) {
      sent.push(payload);
      return true;
    },
  };
  const emit = (kind: string, value: unknown) => {
    for (const listener of listeners.get(kind) ?? []) listener(value);
  };
  const connect = () => {
    for (const listener of connected) listener();
  };
  return { hub: hub as unknown as Hub, emit, connect, sent };
}

const delivery = (fields: MessageInitShape<typeof NotificationSchema>): Notification =>
  create(NotificationSchema, {
    id: 1n,
    kind: "turn_ended",
    session: "a",
    title: "a finished",
    inApp: true,
    os: true,
    ...fields,
  });

function fakeHost() {
  let focused = true;
  let present = true;
  let canNotify = true;
  const watchers: (() => void)[] = [];
  const shown: { title: string; body: string; tag: string; clicked: () => void }[] = [];
  const host: NotificationHost = {
    focused: () => focused,
    present: () => present,
    canNotify: () => canNotify,
    watch: (changed) => watchers.push(changed),
    show: (title, body, tag, clicked) => shown.push({ title, body, tag, clicked }),
  };
  const notify = () => {
    for (const watcher of watchers) watcher();
  };
  const setFocused = (value: boolean) => {
    focused = value;
    notify();
  };
  // Going idle is silent; only the first input after it reports.
  const setPresent = (value: boolean) => {
    present = value;
    if (value) notify();
  };
  const setCanNotify = (value: boolean) => {
    canNotify = value;
    notify();
  };
  return { host, shown, setFocused, setPresent, setCanNotify };
}

function setup(showAlerts?: boolean) {
  const { hub, emit, connect, sent } = fakeHub();
  const sessions = (hub as unknown as { sessions: Value<readonly SessionView[]> }).sessions;
  const notifications = new NotificationsService(hub);
  const workspace = new Workspace(() => true);
  const preferences = { layers: new Value({ device: { showAlerts } }) };
  const app = { hub, workspace, services: { notifications, preferences } } as unknown as AppContext;
  const { host, shown, setFocused, setPresent, setCanNotify } = fakeHost();
  bindNotifications(app, host);
  const endpoint = (hub as unknown as { endpointIdentity: Value<number | undefined> }).endpointIdentity;
  return {
    emit,
    connect,
    sent,
    notifications,
    workspace,
    shown,
    setFocused,
    setPresent,
    setCanNotify,
    sessions,
    endpoint,
  };
}

const dismissals = (sent: ClientPayload[]) => sent.filter((payload) => payload?.case === "dismiss").map((p) => p.value);
const focusReports = (sent: ClientPayload[]) =>
  sent
    .filter((payload) => payload?.case === "focus")
    .map((p) => {
      const { focused, canNotify } = p.value as { focused: boolean; canNotify: boolean };
      return [focused, canNotify];
    });

beforeEach(() => {
  notices.length = 0;
});

describe("notifications service", () => {
  it("applies each pending list whole and forwards deliveries", () => {
    const { hub, emit } = fakeHub();
    const service = new NotificationsService(hub);
    const seen: bigint[] = [];
    service.onDelivery((notification) => seen.push(notification.id));
    emit(
      "attention",
      create(AttentionSchema, { pending: [delivery({ id: 3n, session: "a" }), delivery({ id: 4n, session: "b" })] }),
    );
    expect(service.pending.get().map((n) => n.id)).toEqual([3n, 4n]);
    emit("attention", create(AttentionSchema, { pending: [] }));
    expect(service.pending.get()).toEqual([]);
    emit("notification", delivery({ id: 9n }));
    expect(seen).toEqual([9n]);
  });

  it("reports focus and capability changes once and repeats the last state to each new connection", () => {
    const { hub, connect, sent } = fakeHub();
    const service = new NotificationsService(hub);
    connect();
    expect(focusReports(sent)).toEqual([]);
    service.focus(true, false);
    service.focus(true, false);
    service.focus(true, true);
    service.focus(false, true);
    connect();
    expect(focusReports(sent)).toEqual([
      [true, false],
      [true, true],
      [false, true],
      [false, true],
    ]);
  });

  it("sends no empty dismissal", () => {
    const { hub, sent } = fakeHub();
    const service = new NotificationsService(hub);
    service.dismiss([]);
    service.dismiss([2n]);
    expect(dismissals(sent)).toEqual([{ ids: [2n] }]);
  });
});

describe("notification presentation", () => {
  it("toasts in a focused window and leaves system notifications for an unfocused one", () => {
    const { emit, shown, setFocused } = setup();
    emit("notification", delivery({ body: "Worked for 40s" }));
    expect(notices.map((n) => [n.text, n.tone])).toEqual([["a finished: Worked for 40s", "success"]]);
    expect(shown).toEqual([]);

    setFocused(false);
    emit("notification", delivery({ kind: "session_died", title: "a exited", body: "status 1" }));
    expect(notices.at(-1)?.tone).toBe("danger");
    expect(shown.map((n) => [n.title, n.body, n.tag])).toEqual([["a exited", "status 1", "slopworld-a"]]);
  });

  it("honours the delivery's channels and this device's alert preference", () => {
    const { emit, shown } = setup(false);
    // The workspace alert is muted on this device, so the system channel carries it even while focused.
    emit("notification", delivery({}));
    expect(notices).toEqual([]);
    expect(shown).toHaveLength(1);
    // Another client was focused more recently: the daemon cleared `os` for this one.
    emit("notification", delivery({ os: false }));
    expect(shown).toHaveLength(1);
  });

  it("stays quiet about the session the user is looking at and leaves it pending", () => {
    const { emit, sent, workspace, shown, setFocused } = setup();
    workspace.open("terminal", { session: "a" });
    emit("notification", delivery({ id: 5n, kind: "needs_input", persistent: true }));
    expect(notices).toEqual([]);
    // Seeing never removes an Inbox item: only the daemon or an explicit dismissal does.
    expect(dismissals(sent)).toEqual([]);

    // Unfocused, the same session notifies like any other.
    setFocused(false);
    emit("notification", delivery({ id: 6n, kind: "needs_input", persistent: true }));
    expect(shown).toHaveLength(1);
  });

  it("still alerts a failure of the session the user is looking at, and leaves it pending", () => {
    const { emit, sent, workspace, shown } = setup();
    workspace.open("terminal", { session: "a" });
    emit("notification", delivery({ id: 8n, kind: "session_died", title: "a exited", persistent: true }));
    expect(notices.map((n) => [n.text, n.tone])).toEqual([["a exited", "danger"]]);
    expect(dismissals(sent)).toEqual([]);
    expect(shown).toEqual([]);
  });

  it("keeps a session's pending notifications when its pane gains focus", () => {
    const { emit, sent, workspace, setFocused, notifications } = setup();
    setFocused(false);
    workspace.open("terminal", { session: "b" });
    emit("attention", create(AttentionSchema, { pending: [delivery({ id: 7n, session: "a", persistent: true })] }));
    workspace.open("terminal", { session: "a" });
    setFocused(true);
    expect(dismissals(sent)).toEqual([]);
    expect(notifications.pending.get().map((n) => n.id)).toEqual([7n]);
  });

  it("leaves a latched bell alone while the session has a pending notification", () => {
    const { emit, sent, workspace, sessions } = setup();
    emit("attention", create(AttentionSchema, { pending: [delivery({ id: 7n, session: "a", persistent: true })] }));
    workspace.open("terminal", { session: "a" });
    sessions.set([create(SessionViewSchema, { name: "a", runtime: { bell: true } }), sessions.get()[1]!]);
    // A dismissal naming the session would remove its pending entry too.
    expect(dismissals(sent)).toEqual([]);
  });

  it("opens a decision's notification in the Inbox", () => {
    const { emit, workspace, shown, setFocused } = setup();
    emit("notification", delivery({ id: 3n, kind: "decision", session: "", decision: "d-1", title: "Land SW-1?" }));
    expect(notices.map((n) => [n.text, n.tone, n.action?.label])).toEqual([["Land SW-1?", "info", "Open"]]);
    notices[0]!.action!.run();
    const opened = () => {
      const layout = workspace.layout.get();
      const focused = workspace.focused.get();
      return layout && focused ? findPane(layout, focused)?.pane : undefined;
    };
    expect(opened()).toMatchObject({ view: "inbox", props: { decision: "d-1" } });

    setFocused(false);
    emit("notification", delivery({ id: 4n, kind: "decision", session: "", decision: "d-2", title: "Deploy?" }));
    expect(shown.map((n) => n.tag)).toEqual(["slopworld-d-2"]);
    shown[0]!.clicked();
    expect(opened()).toMatchObject({ view: "inbox", props: { decision: "d-2" } });
    // Opening the same decision again is a new navigation: the Inbox scrolls to it again.
    const nav = opened()?.props.nav;
    shown[0]!.clicked();
    expect(opened()?.props.nav).not.toBe(nav);
  });

  it("sends no dismissal for a latched bell on the focused pane, whatever arrives first on connect", () => {
    const { emit, sent, workspace, sessions, notifications } = setup();
    workspace.open("terminal", { session: "a" });
    // A connect sends the sessions (bell latched) before the pending list.
    sessions.set([create(SessionViewSchema, { name: "a", runtime: { bell: true } }), sessions.get()[1]!]);
    expect(dismissals(sent)).toEqual([]);
    emit(
      "attention",
      create(AttentionSchema, {
        pending: [delivery({ id: 7n, session: "a", persistent: true }), delivery({ id: 8n, session: "b" })],
      }),
    );
    expect(dismissals(sent)).toEqual([]);
    expect(notifications.pending.get().map((n) => n.id)).toEqual([7n, 8n]);
  });

  it("checks at the click that the daemon and the session are still there", () => {
    const { emit, workspace, sessions, endpoint, shown, setFocused } = setup();
    const views = () => {
      const layout = workspace.layout.get();
      return layout ? ["inbox", "terminal"].filter((view) => findView(layout, view)) : [];
    };
    emit("notification", delivery({ id: 3n, kind: "decision", session: "", decision: "d-1", title: "Land SW-1?" }));
    emit("notification", delivery({ id: 4n, session: "b" }));
    setFocused(false);
    emit("notification", delivery({ id: 5n, session: "a" }));

    // The session went away after the delivery: no terminal for it.
    sessions.set(sessions.get().filter((session) => session.name !== "b"));
    notices[1]!.action!.run();
    expect(views()).toEqual([]);
    expect(notices.at(-1)?.text).toBe("b is no longer running");

    // Another daemon now: neither its decision nor its session is this one's.
    endpoint.set(2);
    notices[0]!.action!.run();
    shown[0]!.clicked();
    expect(views()).toEqual([]);
    expect(notices.at(-1)?.text).toBe("a finished: this came from another daemon");
  });

  it("opens a flow's notice in the Inbox, or its run when it was not kept", () => {
    const { workspace, emit } = setup();
    const views = () => {
      const layout = workspace.layout.get();
      return layout ? ["inbox", "run"].filter((view) => findView(layout, view)) : [];
    };
    const notice = {
      kind: "flow_notice",
      session: "",
      title: "flow:tidy#r1: Done",
      project: "p1",
      about: [{ kind: "run", id: "r1", label: "flow:tidy#r1" }],
    };
    emit("notification", delivery({ ...notice, id: 3n, persistent: false }));
    notices[0]!.action!.run();
    expect(views()).toEqual(["run"]);
    emit("notification", delivery({ ...notice, id: 4n, persistent: true }));
    notices[1]!.action!.run();
    expect(views()).toContain("inbox");
  });

  it("shows a failed run as a failure, and opens it as it opens a flow's notice", () => {
    const { workspace, emit } = setup();
    const failed = {
      kind: "flow_failed",
      session: "",
      title: "flow:tidy#r1 failed",
      body: "line 3: nope",
      project: "p1",
      about: [{ kind: "run", id: "r1", label: "flow:tidy#r1" }],
    };
    emit("notification", delivery({ ...failed, id: 3n, persistent: false }));
    expect(notices[0]).toMatchObject({ text: "flow:tidy#r1 failed: line 3: nope", tone: "danger" });
    notices[0]!.action!.run();
    expect(findView(workspace.layout.get()!, "run")).toBeTruthy();
    emit("notification", delivery({ ...failed, id: 4n, persistent: true }));
    notices[1]!.action!.run();
    expect(findView(workspace.layout.get()!, "inbox")).toBeTruthy();
  });

  it("offers Open only for a session the client knows", () => {
    const { emit } = setup();
    emit("notification", delivery({ session: "gone", kind: "task_failed", title: "x failed a task" }));
    emit("notification", delivery({ session: "b" }));
    expect(notices.map((n) => n.action?.label)).toEqual([undefined, "Open"]);
  });

  it("tells the daemon whether this client can show system notifications, as that changes", () => {
    const { sent, setFocused, setCanNotify } = setup();
    setCanNotify(false);
    setFocused(false);
    setCanNotify(true);
    expect(focusReports(sent)).toEqual([
      [true, true],
      [true, false],
      [false, false],
      [false, true],
    ]);
  });

  it("notifies about the focused session when nobody has touched the window for a while", () => {
    const { emit, sent, workspace, shown, setPresent } = setup();
    workspace.open("terminal", { session: "a" });
    setPresent(false);
    emit("notification", delivery({ id: 5n, kind: "needs_input", persistent: true }));
    expect(notices.map((n) => n.tone)).toEqual(["info"]);
    // Nobody is watching the focused window, so the system channel carries it as well.
    expect(shown).toHaveLength(1);
    expect(dismissals(sent)).toEqual([]);
  });

  it("keeps an idle window's pending marks when the user comes back", () => {
    const { emit, sent, workspace, setPresent } = setup();
    workspace.open("terminal", { session: "a" });
    setPresent(false);
    emit("attention", create(AttentionSchema, { pending: [delivery({ id: 7n, session: "a", persistent: true })] }));
    setPresent(true);
    expect(dismissals(sent)).toEqual([]);
  });
});
