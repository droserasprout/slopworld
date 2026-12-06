//! Worker launch settings keep the resolved commit separate from editable base text.

import type { RequestOf } from "../../protocol/rpc";

export function workerRequest(draft: {
  name: string;
  project: string;
  worktree: string;
  worktreeName: string;
  commit: string;
  template: string;
  body: string;
  durable: boolean;
}): RequestOf<"workers", "POST"> {
  const newWorktree = draft.worktree === "@new";
  if (newWorktree && !draft.commit) throw new Error("Resolve the new worktree's base revision.");
  return {
    name: draft.name.trim() || undefined,
    project: draft.project,
    worktree: newWorktree ? undefined : draft.worktree,
    newWorktree,
    worktreeName: newWorktree ? draft.worktreeName.trim() || undefined : undefined,
    base: newWorktree ? draft.commit : undefined,
    template: draft.template,
    body: draft.body.trim(),
    durable: draft.durable,
  };
}
