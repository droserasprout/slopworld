//! Closing a window over an unsaved draft asks first instead of dropping it.
//!
//! A dialog body registers its draft with `useDialogDraft`; the dialog frame
//! (`Dialogs.tsx`) asks through `closeOrAsk` before Escape or its close cross drops
//! it. A window of its own, such as the board's card window, calls `closeOrAsk` itself.
//! An explicit Cancel discards without asking.

import { createContext, onCleanup, useContext } from "solid-js";
import { showAlert } from "./prompts";

/** The drafts open in one dialog; each reports whether it holds unsaved changes now. */
export class DialogDrafts {
  readonly #drafts = new Set<() => boolean>();

  add(unsaved: () => boolean): () => void {
    this.#drafts.add(unsaved);
    return () => void this.#drafts.delete(unsaved);
  }

  unsaved(): boolean {
    return [...this.#drafts].some((unsaved) => unsaved());
  }
}

/** Provided by the dialog frame around its body; null outside a dialog. */
export const DialogDraftsCtx = createContext<DialogDrafts | null>(null);

/**
 * Ask before the surrounding dialog closes while `unsaved` holds. Outside a dialog
 * this does nothing: a page that keeps its draft needs no question.
 */
export function useDialogDraft(unsaved: () => boolean): void {
  const drafts = useContext(DialogDraftsCtx);
  if (drafts) onCleanup(drafts.add(unsaved));
}

/** Close now when nothing is unsaved; otherwise ask, and close only on Discard. */
export function closeOrAsk(unsaved: boolean, close: () => void, message = "Discard the unsaved changes?"): void {
  if (!unsaved) {
    close();
    return;
  }
  showAlert({
    title: "Unsaved changes",
    message,
    primary: "Discard",
    onPrimary: close,
    secondary: "Keep editing",
    danger: true,
  });
}
