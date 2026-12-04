//! Checkout headings shared by Files, Git and Search (mod `ContentTreeGroup.Checkouts`,
//! `ContentTreeController` fold state). Pure grouping; each tab draws its own rows.

import { Value } from "../../hub/value";
import type { BrowseScope } from "../../app/services/projects";

export interface CheckoutHeading {
  /** Fold identity: the project for a merged row, else the checkout. */
  readonly key: string;
  readonly label: string;
  /** Tooltip path: the checkout root, empty for a project heading. */
  readonly path: string;
  /** The checkout this heading owns, or undefined for a bare project heading. */
  readonly scope?: BrowseScope;
  /** The project heading above a checkout row. */
  readonly parentKey?: string;
  readonly depth: 0 | 1;
  readonly mainCheckout: boolean;
}

const projectKey = (scope: BrowseScope) => `project:${scope.projectId}`;

/** `ContentTreeGroup.CheckoutLabel`: the worktree name and its branch. */
export function checkoutLabel(scope: BrowseScope, branch?: string): string {
  const name = scope.worktree === "main" ? "" : scope.name;
  return !branch ? name : !name ? branch : `${name}  · ${branch}`;
}

/**
 * One heading per project, then one per checkout. A project whose only checkout is
 * main shares a single row. `showRootBranch` puts the main checkout's branch in Git.
 */
export function checkoutHeadings(
  scopes: readonly BrowseScope[], branch: (scope: BrowseScope) => string | undefined, showRootBranch = false,
): CheckoutHeading[] {
  const byProject = new Map<string, BrowseScope[]>();
  for (const scope of scopes) {
    const list = byProject.get(scope.projectId);
    if (list) list.push(scope);
    else byProject.set(scope.projectId, [scope]);
  }
  const headings: CheckoutHeading[] = [];
  for (const project of byProject.values()) {
    const first = project[0]!;
    const merged = project.length === 1 && first.worktree === "main";
    if (!merged) {
      headings.push({ key: projectKey(first), label: first.project, path: "", depth: 0, mainCheckout: false });
    }
    for (const scope of project) {
      const own = checkoutLabel(scope, branch(scope));
      let label = merged ? scope.project : own;
      if (showRootBranch && scope.worktree === "main" && own.length > 0) {
        label = merged ? `${scope.project}  · ${own}` : `· ${own}`;
      }
      headings.push({
        key: merged ? projectKey(scope) : scope.key, label, path: scope.root, scope,
        parentKey: merged ? undefined : projectKey(scope), depth: merged ? 0 : 1,
        mainCheckout: scope.worktree === "main",
      });
    }
  }
  return headings;
}

/** Folded headings and directories; everything starts open, as in the mod. */
export class FoldState {
  readonly collapsed = new Value<ReadonlySet<string>>(new Set());

  isCollapsed(key: string): boolean {
    return this.collapsed.get().has(key);
  }

  toggle(key: string): void {
    this.set(key, !this.isCollapsed(key));
  }

  set(key: string, collapsed: boolean): void {
    const current = this.collapsed.get();
    if (current.has(key) === collapsed) return;
    const next = new Set(current);
    if (collapsed) next.add(key);
    else next.delete(key);
    this.collapsed.set(next);
  }

  setAll(keys: Iterable<string>, collapsed: boolean): void {
    const next = new Set(this.collapsed.get());
    for (const key of keys) {
      if (collapsed) next.add(key);
      else next.delete(key);
    }
    this.collapsed.set(next);
  }

  /** Visible when neither the heading nor its project heading is folded. */
  headingOpen(heading: CheckoutHeading): boolean {
    return !this.isCollapsed(heading.key) && (!heading.parentKey || !this.isCollapsed(heading.parentKey));
  }

  /** Whether a heading row is shown at all (its project heading is open). */
  headingShown(heading: CheckoutHeading): boolean {
    return !heading.parentKey || !this.isCollapsed(heading.parentKey);
  }
}
