//! Admission, status, and footer controls for asynchronous dialogs.

import { createSignal, onSettled } from "solid-js";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "./Fields";

export function useSubmission() {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  let pending = false;
  let disposed = false;
  onSettled(() => () => {
    disposed = true;
  });

  async function run<T>(work: () => Promise<T>, complete?: (result: T) => void) {
    if (pending || disposed) return;
    pending = true;
    // A busy form disables its controls, which drops focus from the one that submitted.
    const held = document.activeElement;
    setBusy(true);
    setError(null);
    try {
      const result = await work();
      if (!disposed) complete?.(result);
    } catch (failure) {
      if (!disposed) setError(describeError(failure));
    } finally {
      pending = false;
      if (!disposed) {
        setBusy(false);
        // After Solid's flush has enabled the control again; focus moved elsewhere stays there.
        queueMicrotask(() => {
          if (held instanceof HTMLElement && document.activeElement === document.body) held.focus();
        });
      }
    }
  }

  return { busy, error, run };
}

export function FormActions(props: {
  close: () => void;
  busy: boolean;
  error: string | null;
  submit: string;
  disabled?: boolean;
  danger?: boolean;
}) {
  return (
    <>
      <div role="status">
        <Status busy={props.busy} error={props.error} />
      </div>
      <footer class="dialog-actions">
        <Button onClick={props.close} disabled={props.busy}>
          Cancel
        </Button>
        <Button type="submit" kind={props.danger ? "danger" : "primary"} disabled={props.busy || props.disabled}>
          {props.submit}
        </Button>
      </footer>
    </>
  );
}
