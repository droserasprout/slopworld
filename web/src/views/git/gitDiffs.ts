//! Resolve the selected Git comparison into a CodeMirror patch pane.

import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { committedPaths, diffPaths, type GitNode, type GitRepo, GitStatus, repoFile } from "../../app/services/git";
import type { BrowseScope } from "../../app/services/projects";
import { fail } from "../../ui/kit/failure";
import { openFileView } from "../readers/targets";

/** The repository-relative path as a checkout-relative one for the file menu, if inside. */
function checkoutRelative(scope: BrowseScope, repo: GitRepo, rel: string): string {
  const abs = `${repo.root.replace(/\/+$/, "")}/${rel}`;
  const prefix = scope.root.replace(/\/+$/, "") + "/";
  return abs.startsWith(prefix) ? abs.slice(prefix.length) : "";
}

/** The comparison `POST /api/git/patch` reads (`git::patch`). */
type Patch = { paths: string[] } & (
  | { mode: "working" | "staged" | "unstaged" | "untracked" }
  | { mode: "committed"; base: string }
);

function launch(
  app: AppContext,
  scope: BrowseScope,
  repo: GitRepo,
  rel: string,
  patch: Patch,
  label: string,
  pinned = false,
): void {
  openFileView(
    app,
    "code",
    {
      intent: "diff",
      source: "files",
      scope: scope.key,
      root: repo.root,
      checkout: scope.root,
      path: rel ? checkoutRelative(scope, repo, rel) : "",
      label,
      patch: JSON.stringify(patch),
    },
    ["scope", "root", "patch"],
    pinned,
  );
}

/** A whole-file diff against HEAD for a Files or reader row. */
export function openFileDiff(app: AppContext, target: FileTarget): void {
  const changed = app.services.git.changedFile(target);
  const name = target.path.slice(target.path.lastIndexOf("/") + 1);
  if (!changed) {
    fail("Nothing to diff", `nothing to diff in ${name}`);
    return;
  }
  const { repo, rel, file } = changed;
  launch(
    app,
    target.scope,
    repo,
    rel,
    { mode: new GitStatus(file.status).untracked ? "untracked" : "working", paths: diffPaths(repo, rel) },
    `diff-${name}`,
  );
}

/** A Git row's diff: a section's own side, or everything under a directory. */
export function openNodeDiff(app: AppContext, repo: GitRepo, node: GitNode, pinned = false): void {
  if (node.committed) {
    openCommittedDiff(app, repo, node.rel, node.name, pinned);
    return;
  }
  const scope = repo.scope;
  // Sections only stage or unstage everything; they have no diff of their own.
  if (node.section) return;
  const prefix = node.rel.replace(/\/+$/, "") + "/";
  const changed = node.directory
    ? [...repo.changes.values()].some((change) => change.path.startsWith(prefix))
    : !!repoFile(repo, node.rel, node.staged);
  if (!changed) {
    fail("Nothing to diff", `nothing to diff in ${node.name}`);
    return;
  }
  const untracked = !node.directory && node.status.untracked;
  launch(
    app,
    scope,
    repo,
    node.rel,
    {
      mode: untracked ? "untracked" : node.staged ? "staged" : "unstaged",
      paths: diffPaths(repo, node.rel, node.staged),
    },
    `${node.staged ? "staged" : "unstaged"}-${node.name}`,
    pinned,
  );
}

/** The whole tree's diff, in the same pane kind a file's opens in. */
export function diffAll(app: AppContext, scope: BrowseScope): void {
  const repo = app.services.git.known(scope.key);
  if (!repo || repo.changed <= 0) {
    fail("Nothing to diff", "nothing to diff");
    return;
  }
  launch(app, scope, repo, "", { mode: "working", paths: [] }, "diff");
}

/** Commits since the parent's merge base, under `rel` or for the whole range when empty. */
function openCommittedDiff(app: AppContext, repo: GitRepo, rel: string, name: string, pinned = false): void {
  const parent = repo.parent;
  const prefix = rel.replace(/\/+$/, "") + "/";
  const changed =
    !!parent?.section &&
    (!rel || [...parent.changes.values()].some((change) => change.path === rel || change.path.startsWith(prefix)));
  if (!parent || !changed) {
    fail("Nothing to diff", `nothing committed since ${parent?.name ?? "the parent"}`);
    return;
  }
  const label = rel ? `committed-${name}` : `committed-${parent.name}`;
  launch(
    app,
    repo.scope,
    repo,
    rel,
    { mode: "committed", paths: rel ? committedPaths(parent, rel) : [], base: parent.mergeBase },
    label,
    pinned,
  );
}

/** The whole branch against its parent, from the merge base. */
export function diffCommitted(app: AppContext, scope: BrowseScope): void {
  const repo = app.services.git.known(scope.key);
  if (!repo) {
    fail("Nothing to diff", "nothing to diff");
    return;
  }
  openCommittedDiff(app, repo, "", "");
}
