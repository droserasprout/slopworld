//! Ctrl+click on a file path in a terminal (`TerminalPanel.PathMenu`).
//!
//! The path resolves against the terminal's current directory, must stay inside the
//! session's checkout, and must exist on the daemon host before a menu appears. The
//! parent listing includes hidden and ignored entries so the sidebar's filters do
//! not decide what a terminal link can open.

import type { AppContext } from "../../app/context";
import { isImage, type FileTarget } from "../../app/services/files";
import { writeClipboard } from "../../platform/clipboard";
import type { TerminalPathRequest } from "../../terminal/links";
import { beforeProseDash, resolveProjectPath } from "../../terminal/pathScan";
import { openMenu, type MenuItem } from "../../ui/kit/overlay";
import { showActionError } from "../agents/sessionUi";
import { fileActionItems } from "../files/FileMenu";
import { openReader } from "../readers/targets";

// Known binary formats; anything else, extensionless files included, reads as text
// (`FileTypes.BinaryExt`).
const BINARY = new Set([
  ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".ico", ".tga", ".mp3", ".wav", ".ogg", ".flac", ".aac",
  ".m4a", ".opus", ".mp4", ".mkv", ".avi", ".mov", ".webm", ".wmv", ".flv", ".pdf", ".ps", ".zip", ".gz", ".tar",
  ".7z", ".rar", ".xz", ".bz2", ".ttf", ".otf", ".woff", ".woff2", ".eot", ".db", ".sqlite", ".sqlite3", ".dll",
  ".so", ".dylib", ".exe", ".bin", ".o", ".a", ".class", ".pyc", ".pyo", ".jar", ".iso", ".img",
]);

export function isTextFile(name: string): boolean {
  const dot = name.lastIndexOf(".");
  return dot < 0 || !BINARY.has(name.slice(dot).toLowerCase());
}

const leaf = (path: string) => path.slice(path.lastIndexOf("/") + 1);

export async function openPathMenu(app: AppContext, request: TerminalPathRequest, x: number, y: number): Promise<void> {
  const { hub, services: { projects } } = app;
  const info = hub.sessions.get().find((session) => session.name === request.session);
  if (!info?.project) return;
  const scope = projects.scopes.get().find((item) => item.project === info.project && item.worktree === (info.worktree || "main"));
  if (!scope) return;
  // Like the mod, a terminal whose directory cannot be read offers nothing.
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
    const listing = await hub.call("browse", "GET", { query: { path: parent, files: true, hidden: true, gitignore: false } });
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
    if (!absolute.startsWith(prefix)) return;
    showPathMenu(app, { scope, path: absolute.slice(prefix.length) }, absolute, request.line, file, x, y);
  } catch (error) {
    showActionError("Could not open the path", error);
  }
}

function showPathMenu(app: AppContext, target: FileTarget, absolute: string, line: number | undefined, isFile: boolean,
  x: number, y: number): void {
  const name = leaf(absolute);
  const items: MenuItem[] = [{
    label: "Focus",
    run: () => {
      app.services.files.reveal(target);
      app.workspace.revealSidebarTab("files");
    },
  }];
  if (isFile && (isTextFile(name) || isImage(name))) {
    items.push({ label: "View", run: () => openReader(app, target, isImage(name) ? undefined : line, "terminal") });
  }
  items.push(...fileActionItems(app, target, !isFile));
  items.push({
    label: "Copy path",
    run: () => void writeClipboard(app.hub.transport.kind, "clipboard", absolute)
      .catch((error: unknown) => showActionError("Copy path", error)),
  });
  openMenu(x, y, items);
}
