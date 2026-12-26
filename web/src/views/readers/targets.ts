//! Reader pane identities, preview slots, and the terminal link handoff.
//!
//! Open files as preview tabs: each collection (Files and Git share
//! one, Search has its own) keeps a single unpinned preview that the next open
//! replaces in place. Pinning (double-click) keeps a pane; pinned panes are never
//! replaced. An already open file is focused instead of opened twice.

import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { Value } from "../../hub/value";
import { narrowScreen } from "../../platform/narrow";
import { openViewNodes, viewCollection } from "../../sidebar/tree/policy";
import { CODE_PLACE, findPane, findView, groups, isScreen } from "../../workspace/layout";
import { besideGroup } from "../browse/codeScreen";

/** Preview collections: Files and Git share one, Search has its own. */
export type ReaderCollection = "files" | "search";

/** Times each pane was asked for a line: following the same link again scrolls there again. */
export const lineRequests = new Value<ReadonlyMap<string, number>>(new Map());

function requestLine(app: AppContext, paneId: string): void {
  const layout = app.workspace.layout.get();
  const open = [...lineRequests.get()].filter(([id]) => layout && findPane(layout, id));
  lineRequests.set(new Map(open).set(paneId, (lineRequests.get().get(paneId) ?? 0) + 1));
}

export function openReader(
  app: AppContext,
  target: FileTarget,
  line?: number,
  source = "files",
  pinned = false,
): string {
  const pane = openFileView(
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
  if (line) requestLine(app, pane);
  return pane;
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
  const open = layout && findView(layout, view, match);
  if (open) {
    const id = workspace.open(view, props, { reuseBy });
    if (pinned) pinFileView(app, id);
    return id;
  }
  const collection = viewCollection(view, props);
  // A file opened from an agent goes beside it; from a screen, or with no room, into Code.
  const focused = workspace.focusedPane();
  const beside = !!focused && !isScreen(focused) && !narrowScreen.get();
  const place = beside ? "" : CODE_PLACE;
  const shown = { ...props, place, pinned: pinned ? "1" : "" };
  const slot =
    pinned || !collection
      ? undefined
      : openViewNodes(layout).find(
          (node) =>
            node.collection === collection && !node.pinned && (node.props.place === CODE_PLACE) === (place !== ""),
        );
  if (slot) return workspace.replace(slot.paneId, view, shown);
  if (!beside || focused.view !== "terminal") return workspace.open(view, shown);
  const files = besideGroup(app, focused.id);
  const neighbor = files && layout && groups(layout).find(({ id }) => id === files)?.active;
  if (!neighbor) return workspace.open(view, shown, { side: "right" });
  workspace.focus(neighbor);
  return workspace.open(view, shown);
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
