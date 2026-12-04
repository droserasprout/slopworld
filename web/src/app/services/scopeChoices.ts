//! Which checkouts Files, Git, Search and the Agents tree show (mod `BrowseScopeChoices`).
//! Nothing saved means each project's Main checkout is shown and its other worktrees are
//! opt-in. Only exceptions are stored: a disabled Main, an enabled worktree, or a
//! project's "All worktrees", which also covers worktrees created later.

/** A checkout's identity: project ID and worktree ID; worktree "" names the whole project. */
export function scopeKey(projectId: string, worktree: string): string {
  return JSON.stringify([projectId, worktree]);
}

export type ScopeSelection = "none" | "some" | "all";

export const MAIN = "main";

export class ScopeChoices {
  readonly #exceptions: Set<string>;

  constructor(saved: readonly string[] = []) {
    this.#exceptions = new Set(saved.filter((key) => typeof key === "string" && key));
  }

  /** Sorted, for storage and change detection. */
  save(): string[] {
    return [...this.#exceptions].sort();
  }

  allChosen(projectId: string): boolean {
    return this.#exceptions.has(scopeKey(projectId, ""));
  }

  chosen(projectId: string, worktree: string): boolean {
    if (this.allChosen(projectId)) return true;
    const main = (worktree || MAIN) === MAIN;
    return this.#exceptions.has(scopeKey(projectId, worktree || MAIN)) ? !main : main;
  }

  /** Flip one ready checkout. Leaving All keeps every current checkout chosen first. */
  toggle(projectId: string, worktree: string, siblings: readonly string[]): ScopeChoices {
    const next = new ScopeChoices(this.save());
    if (next.allChosen(projectId)) {
      next.#clear(projectId);
      for (const each of siblings) next.#select(projectId, each);
    }
    const key = scopeKey(projectId, worktree);
    if (!next.#exceptions.delete(key)) next.#exceptions.add(key);
    return next;
  }

  selectAll(projectId: string): ScopeChoices {
    const next = new ScopeChoices(this.save());
    next.#clear(projectId);
    next.#exceptions.add(scopeKey(projectId, ""));
    return next;
  }

  deselectAll(projectId: string): ScopeChoices {
    const next = new ScopeChoices(this.save());
    next.#clear(projectId);
    next.#exceptions.add(scopeKey(projectId, MAIN));
    return next;
  }

  /** Choose one checkout, e.g. one just created; All already covers it. */
  select(projectId: string, worktree: string): ScopeChoices {
    const next = new ScopeChoices(this.save());
    next.#select(projectId, worktree);
    return next;
  }

  #select(projectId: string, worktree: string): void {
    if (this.allChosen(projectId)) return;
    const key = scopeKey(projectId, worktree);
    if (worktree === MAIN) this.#exceptions.delete(key);
    else this.#exceptions.add(key);
  }

  #clear(projectId: string): void {
    for (const key of [...this.#exceptions]) {
      const [id] = JSON.parse(key) as [string, string];
      if (id === projectId) this.#exceptions.delete(key);
    }
  }
}
