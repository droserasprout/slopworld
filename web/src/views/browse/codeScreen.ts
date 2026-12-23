//! The Code screen: a column with the open files, search and every checkout's changes and
//! files (`CodeColumn`), beside the file on show. File panes in it carry `place: code`;
//! others sit beside an agent. This module opens the screen and moves files between the two.

import type { AppContext } from "../../app/context";
import type { BrowseScope } from "../../app/services/projects";
import { Value } from "../../hub/value";
import { narrowScreen } from "../../platform/narrow";
import { CODE_PLACE, findPane, inCode } from "../../workspace/layout";
import { leaveScreens } from "../screens";

/** Search results replace the checkouts while on. */
export const searching = new Value(false);

/** Checkouts whose whole file tree is unfolded below their changes. */
export const openTrees = new Value<ReadonlySet<string>>(new Set());

export function setTreeOpen(key: string, open: boolean): void {
  const next = new Set(openTrees.get());
  if (open) next.add(key);
  else next.delete(key);
  openTrees.set(next);
}

/** Show Code: the last file open in it, or its list when there is none or no room for both. */
export function showCode(app: AppContext, options: { search?: boolean } = {}): void {
  const { workspace } = app;
  const last = workspace.lastPane(inCode);
  if (last && !narrowScreen.get()) workspace.focus(last.id);
  else workspace.open("browse", {}, { reuseBy: [] });
  if (options.search !== undefined) searching.set(options.search);
  workspace.requestScreenFocus(options.search);
}

/** Show Code at its checkouts, whatever file it has open. */
export function showCodeList(app: AppContext): void {
  showCode(app, { search: false });
}

export function toggleCode(app: AppContext): void {
  const pane = app.workspace.focusedPane();
  if (!pane || !inCode(pane)) showCode(app);
  else if (!leaveScreens(app) && pane.view === "browse") app.workspace.close(pane.id);
}

/** Unfold a checkout and its files, so a revealed path has a row. */
export function unfoldFiles(app: AppContext, scope: BrowseScope): void {
  const { git } = app.services;
  git.headings.setAll([`project:${scope.projectId}`, scope.key], false);
  setTreeOpen(scope.key, true);
}

/** The terminal a file can sit beside. */
export function besideTerminal(app: AppContext): { id: string; session: string } | undefined {
  const pane = app.workspace.lastPane((each) => each.view === "terminal");
  return pane?.props.session ? { id: pane.id, session: pane.props.session } : undefined;
}

/** The split that already holds files beside the terminal pane, if any. */
export function besideGroup(app: AppContext, terminal: string): string | undefined {
  const layout = app.workspace.layout.get();
  if (!layout) return undefined;
  const own = findPane(layout, terminal)?.group.id;
  const file = app.sidebar
    .openFiles()
    .find(({ paneId, props }) => props.place !== CODE_PLACE && findPane(layout, paneId)?.group.id !== own);
  return file && findPane(layout, file.paneId)?.group.id;
}

/** Move a file out of Code, next to the last terminal used. */
export function moveBeside(app: AppContext, paneId: string): void {
  const { workspace } = app;
  const terminal = besideTerminal(app);
  const layout = workspace.layout.get();
  const own = layout && terminal && findPane(layout, terminal.id)?.group.id;
  if (!own) return;
  const files = besideGroup(app, terminal.id);
  workspace.setProps(paneId, { place: "" });
  workspace.move(paneId, files ?? own, files ? undefined : "right");
}

/** Move a file from beside an agent into Code. */
export function moveToCode(app: AppContext, paneId: string): void {
  app.workspace.setProps(paneId, { place: CODE_PLACE });
  app.workspace.focus(paneId);
}
