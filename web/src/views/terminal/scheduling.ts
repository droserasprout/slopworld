//! The terminal's timing: work coalesced into the next animation frame, and the cursor's
//! blink phase.

/** Runs `run` on the next animation frame; requests while one is pending share it. */
export class FrameTask {
  #frame = 0;

  constructor(private readonly run: () => void) {}

  request(): void {
    if (this.#frame) return;
    this.#frame = requestAnimationFrame(() => {
      this.#frame = 0;
      this.run();
    });
  }

  cancel(): void {
    if (this.#frame) cancelAnimationFrame(this.#frame);
    this.#frame = 0;
  }
}

/** The blink phase: shown after any input or cursor move, then toggling every half second. */
export class CursorBlink {
  /** The cursor is in its shown phase. */
  on = true;
  #timer = 0;

  constructor(private readonly repaint: () => void) {}

  /** A paint showed a blinking cursor: toggle it after the next half second. */
  arm(): void {
    if (this.#timer) return;
    this.#timer = window.setTimeout(() => {
      this.#timer = 0;
      this.on = !this.on;
      this.repaint();
    }, 500);
  }

  /** Show the cursor and start the phase again. */
  restart(): void {
    this.stop();
    this.on = true;
    this.repaint();
  }

  stop(): void {
    window.clearTimeout(this.#timer);
    this.#timer = 0;
  }
}
