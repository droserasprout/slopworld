//! Reader pane identities, preview slots, and the terminal link handoff.
//!
//! Open files as preview tabs: each collection (Files and Git share
//! one, Search has its own) keeps a single unpinned preview that the next open
//! replaces in place. Pinning (double-click) keeps a pane; pinned panes are never
//! replaced. An already open file is focused instead of opened twice.

import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { openViewNodes, viewCollection } from "../../sidebar/tree/policy";
import { findView } from "../../workspace/layout";

/** Preview collections: Files and Git share one, Search has its own. */
export type ReaderCollection = "files" | "search";

export function openReader(
  app: AppContext,
  target: FileTarget,
  line?: number,
  source = "files",
  pinned = false,
): string {
  return openFileView(
    app,
    "reader",
    {
      scope: target.scope.key,
      path: target.path,
      line: line ? String(line) : "",
      source,
    },
    ["scope", "path", "source"],
    pinned,
  );
}

/** Open a file view through its collection's preview slot. Returns the pane id. */
export function openFileView(
  app: AppContext,
  view: string,
  props: Record<string, string>,
  reuseBy: readonly string[],
  pinned = false,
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
  const slot =
    pinned || !collection
      ? undefined
      : openViewNodes(layout).find((node) => node.collection === collection && !node.pinned);
  if (slot) return workspace.replace(slot.paneId, view, { ...props, pinned: "" });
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
