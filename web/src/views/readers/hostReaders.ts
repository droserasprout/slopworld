//! Host reader sessions: the pager, editor and diff terminals opened for files.
//!
//! A reader is a host shell session with an `intent` and reader metadata, shown in a
//! terminal pane whose props name its preview collection. Pager and diff readers
//! belong to their pane: replacing or closing it stops the session (`Pager.StopIf`).
//! Editors are pinned and outlive their pane.

import type { AppContext } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import { baseName, checkoutPath, type FileTarget } from "../../app/services/files";
import type { BrowseScope } from "../../app/services/projects";
import { fail } from "../../ui/kit/failure";
import { findPane, groups, type LayoutNode } from "../../workspace/layout";
import { openFileView } from "./targets";

export type ReaderCollection = "files" | "search";
export type ReaderIntent = "view" | "search" | "edit" | "diff";

/** Readers whose pane owns the session's lifetime. */
const OWNED = new Set<string>(["view", "search", "diff"]);

interface Launch {
  readonly scope: BrowseScope;
  readonly intent: ReaderIntent;
  readonly command: string;
  /** The pane and session title, without the checkout (the row shows it). */
  readonly label: string;
  /** Absolute host path the reader shows (a file, or the repository for a diff). */
  readonly readerPath: string;
  /** Identity inside the collection: a relative path, or a diff key. */
  readonly key: string;
  /** Relative path for the file menu; empty for a whole-repository diff. */
  readonly path: string;
  readonly line?: number;
  readonly collection: ReaderCollection;
  readonly pinned?: boolean;
  /** A diff's Git command before the pager wraps it, kept so the diff can restart. */
  readonly diff?: string;
}

/** An already open reader pane for this identity, with a live session. */
function findReader(
  app: AppContext,
  scope: string,
  key: string,
  intent: ReaderIntent,
): { paneId: string; session: string } | undefined {
  const layout = app.workspace.layout.get();
  if (!layout) return;
  for (const { panes } of groups(layout)) {
    for (const pane of panes) {
      const props = pane.props;
      if (
        pane.view !== "terminal" ||
        !props.reader ||
        props.scope !== scope ||
        props.key !== key ||
        props.intent !== intent
      )
        continue;
      const session = app.hub.sessions.get().find((entry) => entry.name === props.session);
      if (session?.runtime?.alive) return { paneId: pane.id, session: session.name };
    }
  }
}

/** Start a reader session and return its pane props. */
async function startReader(app: AppContext, spec: Launch): Promise<Record<string, string>> {
  const {
    hub,
    services: { projects, sessions },
  } = app;
  const generation = requireConnection(hub);
  const current = projects.current(spec.scope);
  const reply = await hub.call("run", "POST", {
    body: {
      kind: "shell",
      host: true,
      project: current.project,
      worktree: current.worktree,
      path: spec.readerPath,
      command: spec.command,
      label: spec.label,
      intent: spec.intent,
      reader: {
        path: spec.readerPath,
        key: spec.key,
        scope: current.key,
        line: spec.line && spec.line > 0 ? spec.line : undefined,
        pinned: !!spec.pinned,
      },
    },
  });
  requireConnection(hub, generation);
  if (!reply.ok || !reply.session) throw new Error("The daemon did not start the reader.");
  // A terminal pane for a session the catalog doesn't list yet would close itself.
  await sessions.catalog.refresh();
  requireConnection(hub, generation);
  if (!sessions.catalog.value.get()?.some((entry) => entry.name === reply.session)) {
    throw new Error("The reader session is unavailable.");
  }
  return {
    session: reply.session,
    reader: spec.collection,
    intent: spec.intent,
    scope: current.key,
    key: spec.key,
    path: spec.path,
    line: spec.line ? String(spec.line) : "",
    label: spec.label,
    ...(spec.diff ? { diff: spec.diff } : {}),
  };
}

async function launch(app: AppContext, spec: Launch): Promise<string> {
  return openFileView(app, "terminal", await startReader(app, spec), ["session"], spec.pinned);
}

function filePath(target: FileTarget): string {
  const path = checkoutPath(target.scope.root, target.path);
  if (!path || !target.path) throw new Error("Choose a file inside the checkout.");
  return path;
}

/** A pager or diff pane that can start again with the current reader settings. */
export function restartable(props: Readonly<Record<string, string>>): boolean {
  if (!props.reader || !props.session) return false;
  if (props.intent === "diff") return !!props.diff;
  return (props.intent === "view" || props.intent === "search") && !!props.path && !!props.scope;
}

/**
 * Start a pager or diff again in the same pane, with the current commands and theme:
 * on a changed file or new reader settings
 * (`RestartForAppearance`). The old session stops once no pane shows it
 * (`watchReaderPanes`). Resolves false when the pane moved on meanwhile; the new
 * session is then stopped.
 */
export async function restartReader(
  app: AppContext,
  paneId: string,
  props: Readonly<Record<string, string>>,
): Promise<boolean> {
  const scope = app.services.projects.knownScopes.get().find(({ key }) => key === props.scope);
  if (!scope || !restartable(props)) return false;
  const readers = app.services.readers;
  const tools = await readers.tools();
  const shared = {
    scope,
    label: props.label ?? "",
    key: props.key ?? "",
    path: props.path ?? "",
    pinned: props.pinned === "1",
  };
  let spec: Launch;
  if (props.intent === "diff") {
    const root = scope.root.replace(/\/+$/, "");
    spec = {
      ...shared,
      intent: "diff",
      collection: "files",
      diff: props.diff,
      command: readers.diffCommand(tools, props.diff!),
      readerPath: props.path ? `${root}/${props.path}` : root,
    };
  } else {
    const collection: ReaderCollection = props.reader === "search" ? "search" : "files";
    const line = Number(props.line) || 0;
    const path = filePath({ scope, path: props.path! });
    spec = {
      ...shared,
      intent: collection === "search" ? "search" : "view",
      collection,
      line,
      command: readers.pagerCommand(tools, path, line),
      readerPath: path,
    };
  }
  const next = await startReader(app, spec);
  const layout = app.workspace.layout.get();
  const pane = layout && findPane(layout, paneId)?.pane;
  if (pane?.props.session !== props.session) {
    void app.hub.call("sessionStop", "POST", { params: { name: next.session! } }).catch(() => {});
    return false;
  }
  app.workspace.setProps(paneId, { session: next.session! });
  return true;
}

/** Offer to restart open pagers and diffs after reader settings change. */
export function offerReaderRestart(app: AppContext): void {
  const layout = app.workspace.layout.get();
  if (!layout) return;
  const alive = new Set(
    app.hub.sessions
      .get()
      .filter((entry) => entry.runtime?.alive)
      .map(({ name }) => name),
  );
  const seen = new Set<string>();
  const panes = groups(layout)
    .flatMap(({ panes }) => panes)
    .filter((pane) => {
      const session = pane.props.session ?? "";
      if (pane.view !== "terminal" || !restartable(pane.props) || !alive.has(session) || seen.has(session))
        return false;
      seen.add(session);
      return true;
    })
    .map((pane) => ({ id: pane.id, props: { ...pane.props } }));
  if (!panes.length) return;
  void import("../../ui/kit/prompts").then(({ showAlert }) =>
    showAlert({
      title: "Apply reader settings",
      message: "Restart active pager and diff tabs to apply the new settings? Reading positions may reset.",
      primary: "Yes",
      secondary: "No",
      onPrimary: () => {
        for (const pane of panes)
          void restartReader(app, pane.id, pane.props).catch((error: unknown) =>
            fail("Could not restart the reader", error),
          );
      },
    }),
  );
}

/**
 * View a file in the configured pager. An open
 * reader for the same file is shown instead; a line jump reuses it with `<line>g`.
 */
export async function viewInPager(
  app: AppContext,
  target: FileTarget,
  options: { line?: number; collection?: ReaderCollection; pinned?: boolean } = {},
): Promise<void> {
  const collection = options.collection ?? "files";
  const intent: ReaderIntent = collection === "search" ? "search" : "view";
  const path = filePath(target);
  const open = findReader(app, target.scope.key, target.path, intent);
  if (open) {
    app.workspace.focus(open.paneId);
    if (options.line)
      app.hub.send({ case: "keys", value: { name: open.session, keys: [`${options.line}g`], literal: true } });
    return;
  }
  const readers = app.services.readers;
  const tools = await readers.tools();
  await launch(app, {
    scope: target.scope,
    intent,
    collection,
    pinned: options.pinned,
    line: options.line,
    command: readers.pagerCommand(tools, path, options.line ?? 0),
    label: `${intent === "search" ? "search" : "view"}-${baseName(target.path)}`,
    readerPath: path,
    key: target.path,
    path: target.path,
  });
}

/** Edit a file in the configured editor on the host. */
export async function editFile(app: AppContext, target: FileTarget, line = 0): Promise<void> {
  const path = filePath(target);
  const readers = app.services.readers;
  const tools = await readers.tools();
  await launch(app, {
    scope: target.scope,
    intent: "edit",
    collection: "files",
    pinned: true,
    line,
    command: readers.editorCommand(tools, path, line),
    label: `edit-${baseName(target.path)}`,
    readerPath: path,
    key: target.path,
    path: target.path,
  });
}

/** Open a Git diff in the delta pager. A diff always starts fresh. */
export async function openPagerDiff(
  app: AppContext,
  diff: {
    scope: BrowseScope;
    command: string;
    label: string;
    key: string;
    readerPath: string;
    path: string;
    pinned?: boolean;
  },
): Promise<void> {
  const readers = app.services.readers;
  const tools = await readers.tools();
  await launch(app, {
    scope: diff.scope,
    intent: "diff",
    collection: "files",
    pinned: diff.pinned,
    command: readers.diffCommand(tools, diff.command),
    label: diff.label,
    readerPath: diff.readerPath,
    key: diff.key,
    path: diff.path,
    diff: diff.command,
  });
}

function ownedSessions(layout: LayoutNode | null): Set<string> {
  const owned = new Set<string>();
  if (!layout) return owned;
  for (const { panes } of groups(layout)) {
    for (const pane of panes) {
      if (pane.view === "terminal" && pane.props.reader && OWNED.has(pane.props.intent ?? "") && pane.props.session) {
        owned.add(pane.props.session);
      }
    }
  }
  return owned;
}

/**
 * Whether the daemon itself lists a session as a pager or diff reader. Pane props
 * alone never justify a stop: a pane that once held a reader may show an agent now.
 */
function daemonReader(app: AppContext, name: string): boolean {
  const session = app.hub.sessions.get().find((entry) => entry.name === name);
  return !!session?.runtime?.alive && session.host && OWNED.has(session.intent);
}

/** Stop a pager or diff session once no pane shows it. */
export function watchReaderPanes(app: AppContext): () => void {
  let previous = ownedSessions(app.workspace.layout.get());
  const closeGone = closeEndedReaders(app);
  const stopOrphans = app.workspace.layout.subscribe((layout) => {
    const next = ownedSessions(layout);
    // A restored or cleared layout is not the user closing a reader.
    if (layout) {
      for (const session of previous) {
        if (next.has(session)) continue;
        if (daemonReader(app, session) && app.hub.connected) {
          void app.hub.call("sessionStop", "POST", { params: { name: session } }).catch(() => {});
        }
      }
    }
    previous = next;
  });
  return () => {
    stopOrphans();
    closeGone();
  };
}

/**
 * Close reader and editor panes once the daemon drops their session: pager and editor
 * rows are listed from their sessions, so a stopped (ephemeral, removed) reader leaves
 * with its tab. The first catalog after each connect also closes panes whose session
 * is not listed at all: a saved layout restores panes whose session ended while no
 * client was connected. Later updates close only sessions seen listed and then gone,
 * because a new reader's pane may open before the pushed catalog lists its session.
 */
function closeEndedReaders(app: AppContext): () => void {
  let listed = new Set(app.hub.sessions.get().map(({ name }) => name));
  let snapshot = false;
  const connected = app.hub.onConnected(() => {
    snapshot = true;
  });
  const updates = app.hub.sessions.subscribe((sessions) => {
    // A disconnect empties the catalog; that is not the daemon removing sessions.
    if (!app.hub.connected) return;
    const next = new Set(sessions.map(({ name }) => name));
    const previous = listed;
    const reconcile = snapshot;
    const ended = (name: string) => !next.has(name) && (reconcile || previous.has(name));
    snapshot = false;
    listed = next;
    const layout = app.workspace.layout.get();
    if (!layout) return;
    for (const { panes } of groups(layout)) {
      for (const pane of panes) {
        if (pane.view === "terminal" && pane.props.reader && ended(pane.props.session ?? "")) {
          app.workspace.close(pane.id);
        }
      }
    }
  });
  return () => {
    connected();
    updates();
  };
}
