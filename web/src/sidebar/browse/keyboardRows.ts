//! Keyboard operation of the lists in screens: open files, checkouts, search results,
//! Library and Tasks. Rows keep their own mouse handlers; this owner moves real focus
//! between them, keeping one row in the Tab order (roving tabindex), and turns keys
//! into that row's click, double-click and context-menu events, so each tab keeps one
//! definition of what a row does. Rows are `role="treeitem"` or `role="option"`; fold
//! state and depth come from `aria-expanded` and `aria-level`.
//! The Agents tree keeps its own data-driven cursor (`agents/AgentsTree.tsx`).

const ROW = '[role="treeitem"], [role="option"]';

/** What the key model reads from a row. */
export interface KeyRow {
  readonly level: number;
  /** Undefined for a row that does not fold. */
  readonly expanded?: boolean;
}

/**
 * What a key does: move focus to a row, or run the focused row's own action:
 * `activate` and `toggle` are its click, `pin` its double-click, `menu` its context menu.
 */
type RowStep =
  { readonly kind: "focus"; readonly index: number } | { readonly kind: "activate" | "toggle" | "pin" | "menu" };

/**
 * The step for a key with the row at `at` focused (-1: none). Arrow keys are always
 * consumed, even at either end, so they never scroll the pane instead.
 */
export function rowKeyStep(rows: readonly KeyRow[], at: number, key: string, shift: boolean): RowStep | undefined {
  const last = rows.length - 1;
  if (last < 0) return undefined;
  const focus = (index: number): RowStep => ({ kind: "focus", index });
  switch (key) {
    case "ArrowDown":
      return focus(Math.min(at + 1, last));
    case "ArrowUp":
      return focus(Math.max(at - 1, 0));
    case "Home":
      return focus(0);
    case "End":
      return focus(last);
  }
  const row = rows[at];
  if (!row) return undefined;
  switch (key) {
    case "ArrowRight": {
      if (row.expanded === false) return { kind: "toggle" };
      const child = rows[at + 1];
      return focus(row.expanded && child && child.level > row.level ? at + 1 : at);
    }
    case "ArrowLeft": {
      if (row.expanded === true) return { kind: "toggle" };
      for (let index = at - 1; index >= 0; index--) if (rows[index]!.level < row.level) return focus(index);
      return focus(at);
    }
    case "Enter":
      return { kind: shift ? "pin" : "activate" };
    case "ContextMenu":
      return { kind: "menu" };
    case "F10":
      return shift ? { kind: "menu" } : undefined;
  }
  return undefined;
}

function keyRow(row: HTMLElement): KeyRow {
  const expanded = row.getAttribute("aria-expanded");
  return {
    level: Number(row.getAttribute("aria-level")) || 1,
    expanded: expanded === null ? undefined : expanded === "true",
  };
}

/**
 * Makes a tree or list container keyboard-operable; use as its `ref`. Rows carry
 * `tabindex="-1"` so a click focuses the row itself. The container takes Tab while no
 * row has been focused and hands focus on to a row; the screen keys focus it the same way.
 */
export function keyboardRows(container: HTMLElement): void {
  container.tabIndex = 0;
  container.setAttribute("data-screen-list", "");
  /** The row in the Tab order, and its position for when a rerender replaces it. */
  let current: HTMLElement | undefined;
  let currentIndex = 0;
  /** Focus was in the tree when `current` last had it; a replaced row takes it back. */
  let holding = false;
  /** The browser's own menu event after a handled menu key; the row's menu already opened. */
  let swallowMenu = 0;

  const rows = () => [...container.querySelectorAll<HTMLElement>(ROW)];
  const rowOf = (target: EventTarget | null): HTMLElement | undefined => {
    const row = target instanceof Element ? target.closest<HTMLElement>(ROW) : null;
    return row && container.contains(row) ? row : undefined;
  };
  const adopt = (row: HTMLElement | undefined) => {
    if (current && current !== row) current.tabIndex = -1;
    current = row;
    if (row) {
      row.tabIndex = 0;
      currentIndex = Math.max(0, rows().indexOf(row));
    }
    container.tabIndex = row ? -1 : 0;
  };
  const focusRow = (row: HTMLElement) => {
    row.focus({ preventScroll: true });
    row.scrollIntoView({ block: "nearest" });
  };

  container.addEventListener("focusin", (event) => {
    holding = true;
    if (event.target !== container) {
      // A row, or a button inside one: that row is where Tab returns.
      const row = rowOf(event.target);
      if (row) adopt(row);
      return;
    }
    // Back to the row the keyboard left, else the selected row, else the first.
    const list = rows();
    const start =
      (current?.isConnected ? current : undefined) ??
      list.find((row) => row.classList.contains("selected") || row.getAttribute("aria-selected") === "true") ??
      list[0];
    if (start) focusRow(start);
  });

  container.addEventListener("focusout", (event) => {
    const next = event.relatedTarget;
    if (next instanceof Node && container.contains(next)) return;
    if (next) {
      holding = false;
      return;
    }
    // Focus went nowhere: a click on blank space, or the row was removed. Decide once
    // the rerender, if any, has run.
    const left = event.target;
    setTimeout(() => {
      if (left instanceof Node && left.isConnected && !container.contains(document.activeElement)) holding = false;
    });
  });

  // A rerender that drops the current row (a staged file, a refreshed listing) hands
  // its place to the row now at the same position.
  new MutationObserver(() => {
    if (!current) return;
    const list = rows();
    if (current.isConnected) {
      currentIndex = Math.max(0, list.indexOf(current));
      return;
    }
    const next = list[Math.min(currentIndex, list.length - 1)];
    const refocus = holding && (document.activeElement === null || document.activeElement === document.body);
    current = undefined;
    adopt(next);
    // With no row left, the container keeps focus in the tab.
    if (refocus) (next ?? container).focus({ preventScroll: true });
  }).observe(container, { childList: true, subtree: true });

  container.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    const row = rowOf(event.target);
    // A row's own button keeps Enter, Space and its menu key; arrows still move rows.
    const onButton = event.target !== container && event.target !== row;
    if (onButton && !["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    const list = rows();
    const step = rowKeyStep(list.map(keyRow), row ? list.indexOf(row) : -1, event.key, event.shiftKey);
    if (!step) return;
    event.preventDefault();
    event.stopPropagation();
    if (step.kind === "focus") {
      focusRow(list[step.index]!);
      return;
    }
    if (!row) return;
    if (step.kind === "pin") {
      // As a real double-click: the click (select, preview) first, then the pin.
      row.click();
      row.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true, detail: 2 }));
    } else if (step.kind === "menu") {
      const rect = row.getBoundingClientRect();
      swallowMenu = event.timeStamp;
      row.dispatchEvent(
        new MouseEvent("contextmenu", {
          bubbles: true,
          cancelable: true,
          button: 2,
          clientX: rect.left,
          clientY: rect.bottom,
        }),
      );
    } else row.click();
  });

  // A real right-click is never the engine's echo of the menu key.
  container.addEventListener("pointerdown", () => {
    swallowMenu = 0;
  });

  container.addEventListener(
    "contextmenu",
    (event) => {
      // Some engines still send their own menu event for a prevented menu key.
      if (!event.isTrusted || !swallowMenu || event.timeStamp - swallowMenu > 500) return;
      swallowMenu = 0;
      event.preventDefault();
      event.stopPropagation();
    },
    true,
  );
}

/** A screen's key: focus its tree or list, or its search field. */
export function focusScreenContent(root: ParentNode, search: boolean): void {
  const lists = [...root.querySelectorAll<HTMLElement>("[data-screen-list]")];
  const target = search ? root.querySelector<HTMLElement>("[data-screen-search]") : lists.at(-1);
  // The list starts under headings a scroll to it would push away.
  target?.focus({ preventScroll: true });
}
