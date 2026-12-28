//! The browser's own context menu appears only where it does something for the user:
//! text fields (paste, spelling) and links (open in a new tab). Everywhere else a
//! right-click shows SlopWorld's menu for that spot, or nothing.

/** Text fields and links keep the browser's own right-click and middle-click. */
export function keepsBrowserDefault(target: Pick<Element, "closest"> | null): boolean {
  return !!target?.closest("input, textarea, [contenteditable=''], [contenteditable='true'], a[href]");
}

/** Cancels the browser menu before component handlers run; their own menus still open. */
export function suppressNativeContextMenu(root: Document = document): void {
  root.addEventListener(
    "contextmenu",
    (event) => {
      const target = event.target instanceof Element ? event.target : null;
      if (!keepsBrowserDefault(target)) event.preventDefault();
    },
    true,
  );
}
