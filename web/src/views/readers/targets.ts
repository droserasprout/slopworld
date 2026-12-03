//! Reader pane identities, preview slots, and the terminal link handoff.
//!
//! Open files follow the mod's pager tabs: each collection (Files and Git share
//! one, Search has its own) keeps a single unpinned preview that the next open
//! replaces in place. Pinning (double-click) keeps a pane; pinned panes are never
//! replaced. An already open file is focused instead of opened twice.

import { currentApp, type AppContext } from "../../app/context";
import { checkoutPath, type FileTarget } from "../../app/services/files";
import { openViewNodes, viewCollection } from "../../sidebar/tree/policy";
import { terminalLinkHandlers } from "../../terminal/links";
import { findView } from "../../workspace/layout";

export function openReader(app: AppContext, target: FileTarget, line?: number, source = "files", pinned = false): string {
  return openFileView(app, "reader", {
    scope: target.scope.key, path: target.path,
    line: line ? String(line) : "", source,
  }, ["scope", "path", "source"], pinned);
}

/** Open a file view through its collection's preview slot. Returns the pane id. */
export function openFileView(
  app: AppContext, view: string, props: Record<string, string>, reuseBy: readonly string[], pinned = false,
): string {
  const { workspace } = app;
  const layout = workspace.layout.get();
  const match = Object.fromEntries(reuseBy.map((key) => [key, props[key] ?? ""]));
  if (layout && findView(layout, view, match)) {
    const id = workspace.open(view, props, { reuseBy });
    if (pinned) pinFileView(app, id);
    return id;
  }
  const collection = viewCollection(view, props);
  const slot = pinned || !collection ? undefined
    : openViewNodes(layout).find((node) => node.collection === collection && !node.pinned);
  if (slot) {
    workspace.replace(slot.paneId, view, { ...props, pinned: "" });
    return slot.paneId;
  }
  return workspace.open(view, { ...props, pinned: pinned ? "1" : "" });
}

export function pinFileView(app: AppContext, paneId: string): void {
  app.workspace.setProps(paneId, { pinned: "1" });
}

export function parseLineTarget(value: string): number | undefined {
  if (!/^\d+$/.test(value)) return;
  const line = Number(value);
  if (line > 0 && Number.isSafeInteger(line)) return line;
}

export function resolveRelative(directory: string, relative: string): string | undefined {
  const parts = directory ? directory.split("/") : [];
  for (const part of relative.split("/")) {
    if (part === "..") {
      if (!parts.length) return;
      parts.pop();
    } else if (part && part !== ".") {
      parts.push(part);
    }
  }
  return parts.join("/") || undefined;
}

terminalLinkHandlers.register(({ session, path, line }) => {
  const app = currentApp();
  const info = app.hub.sessions.get().find((item) => item.name === session);
  const scope = app.services.projects.scopes.get().find((item) =>
    info?.project === item.project && (info.worktree || "main") === item.worktree);
  if (!scope || !info || path.startsWith("~/")) throw new Error("This terminal path has no available checkout scope.");

  const root = checkoutPath(scope.root, "")!;
  const prefix = root === "/" ? "/" : root + "/";
  const directory = info.dir.replace(/\/+$/, "") || "/";
  const relative = path.startsWith("/")
    ? path.startsWith(prefix) ? resolveRelative("", path.slice(prefix.length)) : undefined
    : directory === root
      ? resolveRelative("", path)
      : directory.startsWith(prefix) ? resolveRelative(directory.slice(prefix.length), path) : undefined;
  if (!relative || !checkoutPath(root, relative)) throw new Error("This terminal path is outside the checkout.");
  openReader(app, { scope, path: relative }, line, "terminal");
});
