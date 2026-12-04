//! Git mutations shared by the Git sidebar and the palette (mod `GitView.Actions`):
//! a success notice and a failure notice, the status refresh is the service's.

import type { AppContext } from "../../app/context";
import { hasStaged, type GitOperation, type GitRepo } from "../../app/services/git";
import type { BrowseScope } from "../../app/services/projects";
import { fail } from "../../ui/kit/failure";
import { showNotice } from "../../ui/kit/notice";
import { promptText } from "../../ui/kit/prompts";

export function mutateRepo(app: AppContext, repo: GitRepo, operation: GitOperation, notice: string): void {
  void app.services.git.mutate(repo.scope, operation).then(
    () => showNotice(notice, "success"),
    (error: unknown) => fail("Git", error),
  );
}

export function stageAll(app: AppContext, scope: BrowseScope): void {
  const repo = app.services.git.known(scope.key);
  if (!repo || repo.changed <= 0) fail("Git", "nothing to stage");
  else mutateRepo(app, repo, { case: "stageAll", value: {} }, "staged all changes");
}

export function unstageAll(app: AppContext, scope: BrowseScope): void {
  const repo = app.services.git.known(scope.key);
  if (!repo || !hasStaged(repo)) fail("Git", "no staged changes to unstage");
  else mutateRepo(app, repo, { case: "unstageAll", value: {} }, "unstaged all changes");
}

/** Ask for a message, then commit the staged changes (mod `GitCommitDialog`). */
export function commitStaged(app: AppContext, scope: BrowseScope): void {
  const repo = app.services.git.known(scope.key);
  if (!repo || !hasStaged(repo)) {
    fail("Git", "no staged changes to commit");
    return;
  }
  promptText({
    title: `Commit '${scope.label}'`,
    note: "Only staged changes will be committed.",
    action: "Commit",
    validate: (message) => message.trim() ? null : "Enter a commit message.",
    submit: async (message) => {
      const current = app.services.git.known(scope.key);
      if (!current || !hasStaged(current)) throw new Error("no staged changes to commit");
      await app.services.git.mutate(scope, { case: "commit", value: message.trim() });
      showNotice("committed changes", "success");
    },
  });
}
