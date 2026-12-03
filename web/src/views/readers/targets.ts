//! Reader pane identities and the terminal link handoff.

import { currentApp, type AppContext } from "../../app/context";
import { checkoutPath, type FileTarget } from "../../app/services/files";
import { terminalLinkHandlers } from "../../terminal/links";

export function openReader(app: AppContext, target: FileTarget, line?: number, source = "files"): void {
  app.workspace.open("reader", {
    scope: target.scope.key, path: target.path,
    line: line ? String(line) : "", source,
  }, { reuseBy: ["scope", "path", "source"] });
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
