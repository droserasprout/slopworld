//! Ctrl+click on a file path in a terminal (`TerminalPanel.PathMenu`).
//!
//! The path resolves against the terminal's current directory, must stay inside the
//! session's checkout, and must exist on the daemon host before a menu appears. The
//! parent listing includes hidden and ignored entries so the sidebar's filters do
//! not decide what a terminal link can open.

import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { writeClipboard } from "../../platform/clipboard";
import type { TerminalPathRequest } from "../../terminal/links";
import { beforeProseDash, resolveProjectPath } from "../../terminal/pathScan";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";
import { showActionError } from "../agents/sessionUi";
import { editInEditor, fileActionItems, focusInFiles, openInItems, viewFile } from "../files/FileMenu";
import { isImage, isText } from "../files/fileTypes";

const leaf = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/** The newest Ctrl+click; an older one still reading the daemon shows nothing. */
let latestRequest = 0;

export async function openPathMenu(app: AppContext, request: TerminalPathRequest, x: number, y: number): Promise<void> {
  const {
    hub,
    services: { projects },
  } = app;
  const id = ++latestRequest;
  const generation = hub.generation;
  // The menu opens at the click after daemon reads; a later click or a reconnect wins.
  const current = () => id === latestRequest && generation === hub.generation;
  const info = hub.sessions.get().find((session) => session.name === request.session);
  if (!info?.project) return;
  const scope = projects.scopes
    .get()
    .find((item) => item.project === info.project && item.worktree === (info.worktree || "main"));
  if (!scope) return;
  // A terminal whose directory cannot be read offers nothing.
  let cwd: string;
  try {
    cwd = (await hub.call("sessionCwd", "GET", { params: { name: info.name } })).path;
  } catch {
    return;
  }
  let absolute = resolveProjectPath(scope.root, cwd, request.path);
  if (!absolute) return;

  try {
    absolute = absolute.replace(/\/+$/, "");
    const parent = absolute.slice(0, absolute.lastIndexOf("/")) || "/";
    const name = leaf(absolute);
    const listing = await hub.call("browse", "GET", {
      query: { path: parent, files: true, hidden: true, gitignore: false },
    });
    let directory = listing.dirs.includes(name);
    let file = listing.files.includes(name);
    if (!directory && !file && !listing.truncated) {
      const candidate = beforeProseDash(name);
      if (candidate !== undefined) {
        directory = listing.dirs.includes(candidate);
        file = listing.files.includes(candidate);
        if (directory || file) absolute = parent.replace(/\/+$/, "") + "/" + candidate;
      }
    }
    if (!directory && !file) {
      // A capped listing cannot establish absence: stat the path, then try it as a folder.
      if (!listing.truncated) return;
      const stat = await hub.call("fileStat", "GET", { query: { path: absolute } });
      if (!stat.isFile) await hub.call("browse", "GET", { query: { path: absolute, limit: 1 } });
      file = stat.isFile;
    }
    const prefix = scope.root.replace(/\/+$/, "") + "/";
    if (!absolute.startsWith(prefix) || !current()) return;
    showPathMenu(app, { scope, path: absolute.slice(prefix.length) }, absolute, request.line, file, x, y);
  } catch (error) {
    if (current()) showActionError("Could not open the path", error);
  }
}

function showPathMenu(
  app: AppContext,
  target: FileTarget,
  absolute: string,
  line: number | undefined,
  isFile: boolean,
  x: number,
  y: number,
): void {
  const name = leaf(absolute);
  const items: MenuItem[] = [{ label: "Focus", run: () => focusInFiles(app, target) }];
  if (isFile && (isText(name) || isImage(name))) {
    items.push({ label: "View", run: () => viewFile(app, target, line ?? 0) });
    if (isText(name)) items.push({ label: "Edit", run: () => editInEditor(app, target, line ?? 0) });
  }
  items.push(...openInItems(app, target), ...fileActionItems(app, target));
  items.push({
    label: "Copy path",
    run: () =>
      void writeClipboard(app.hub.transport.kind, "clipboard", absolute).catch((error: unknown) =>
        showActionError("Copy path", error),
      ),
  });
  openMenu(x, y, items);
}
