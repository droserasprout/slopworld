//! When the flow editor asks the daemon for diagnostics, and which answer it shows.
//!
//! `@codemirror/lint`'s own `linter` cannot be told to check again: `forceLinting` only runs
//! a check whose timer is still pending, so a check dropped after it started (its reply came
//! from an old connection) would leave the draft unchecked until the next edit. This adapter
//! keeps the same contract with explicit control: an edit waits `delay` for typing to stop,
//! `now` starts a fresh check at once whatever is in flight, and only the newest check's
//! answer is applied, and only while the document is the one it checked. Diagnostics go into
//! the editor state with `setDiagnostics`, which `lintGutter` and the hover read.

import { type Diagnostic, setDiagnostics } from "@codemirror/lint";
import type { EditorState, TransactionSpec } from "@codemirror/state";

/** The editor as the adapter uses it; an `EditorView` is one. */
export interface LintTarget {
  readonly state: EditorState;
  dispatch(spec: TransactionSpec): void;
}

export interface LintTimers {
  setTimeout(run: () => void, ms: number): unknown;
  clearTimeout(timer: unknown): void;
}

const browserTimers: LintTimers = {
  setTimeout: (run, ms) => setTimeout(run, ms),
  clearTimeout: (timer) => clearTimeout(timer as ReturnType<typeof setTimeout>),
};

/** Diagnostics for a state; null leaves none. A failure is logged by the caller's source. */
export type LintSource = (state: EditorState) => Promise<readonly Diagnostic[] | null>;

export class FlowLint {
  #timer: unknown;
  /** Bumped by every check started and by `destroy`: an older answer is dropped. */
  #run = 0;
  #alive = true;

  constructor(
    private readonly target: LintTarget,
    private readonly source: LintSource,
    private readonly delay: number,
    private readonly timers: LintTimers = browserTimers,
  ) {}

  /** The document changed: check once typing stops for `delay`. */
  changed(): void {
    if (!this.#alive) return;
    this.#cancel();
    this.#timer = this.timers.setTimeout(() => {
      this.#timer = undefined;
      void this.#check();
    }, this.delay);
  }

  /** Check now, superseding any check pending or in flight (after a reconnect or a reset). */
  now(): void {
    if (!this.#alive) return;
    this.#cancel();
    void this.#check();
  }

  destroy(): void {
    this.#alive = false;
    this.#run++;
    this.#cancel();
  }

  #cancel(): void {
    if (this.#timer !== undefined) this.timers.clearTimeout(this.#timer);
    this.#timer = undefined;
  }

  async #check(): Promise<void> {
    const run = ++this.#run;
    const state = this.target.state;
    let found: readonly Diagnostic[] | null;
    try {
      found = await this.source(state);
    } catch {
      // The source reports its own failures (the page shows them); keep what is shown.
      return;
    }
    if (run !== this.#run || this.target.state.doc !== state.doc) return;
    this.target.dispatch(setDiagnostics(this.target.state, found ?? []));
  }
}
