//! The terminal's hidden text field: typed text goes to the terminal as soon as it
//! lands, and an input method's composition only once it is committed.

export interface TextInputTimers {
  setTimeout(run: () => void, ms: number): unknown;
  clearTimeout(timer: unknown): void;
}

const browserTimers: TextInputTimers = {
  setTimeout: (run, ms) => setTimeout(run, ms),
  clearTimeout: (timer) => clearTimeout(timer as ReturnType<typeof setTimeout>),
};

export class TerminalTextInput {
  #composing = false;
  /** Text an input method committed, sent by the input event after it or a fallback timer. */
  #commit: string | undefined;
  #timer: unknown;

  constructor(
    private readonly field: () => { value: string },
    private readonly send: (text: string) => void,
    private readonly timers: TextInputTimers = browserTimers,
  ) {}

  /** An input method composition is open: its text is not final yet. */
  get composing(): boolean {
    return this.#composing;
  }

  /** Send what the field holds, a committed composition first, and empty it. */
  flush(): void {
    const text = this.#commit ?? this.field().value;
    this.#commit = undefined;
    this.field().value = "";
    if (text) this.send(text);
  }

  /** Send the field unless a composition is open, as before a paste or a pointer action. */
  settle(): void {
    if (!this.#composing) this.flush();
  }

  /** The input method owns this key press. */
  ownsKey(event: Pick<KeyboardEvent, "isComposing" | "keyCode">): boolean {
    return event.isComposing || this.#composing || event.keyCode === 229;
  }

  /** Send a committed composition still waiting for its input event, so a key follows it. */
  sendCommit(): void {
    if (this.#commit !== undefined) this.flush();
  }

  input(event: Pick<InputEvent, "isComposing">): void {
    if (!this.#composing && !event.isComposing) this.flush();
  }

  compositionStart(): void {
    this.sendCommit();
    this.#composing = true;
  }

  compositionEnd(data: string): void {
    if (!this.#composing) return;
    this.#composing = false;
    this.#commit = data;
    // Some engines dispatch a final input after compositionend. That input or this
    // fallback drains the commit, whichever comes first.
    this.#stopTimer();
    this.#timer = this.timers.setTimeout(() => this.sendCommit(), 0);
  }

  /** Focus left: typed text goes out; an open composition is dropped. */
  blur(): void {
    if (this.#composing) this.field().value = "";
    else this.flush();
    this.#composing = false;
  }

  /** Empty the field without sending it. */
  discard(): void {
    this.field().value = "";
  }

  /** Forget everything pending, as when the terminal resets. */
  reset(): void {
    this.#stopTimer();
    this.#commit = undefined;
    this.#composing = false;
    this.discard();
  }

  dispose(): void {
    this.#stopTimer();
  }

  #stopTimer(): void {
    if (this.#timer !== undefined) this.timers.clearTimeout(this.#timer);
    this.#timer = undefined;
  }
}
