//! Wheel routing. Preserve touchpad magnitudes while bounding a single app report.
//! History moves by fractions of a line and eases each notch in (`SmoothScroll`).

export type WheelAction =
  | { kind: "history"; lines: number }
  | { kind: "mouse"; action: "wheelup" | "wheeldown"; count: number }
  | { kind: "keys"; key: "Up" | "Down" | "Left" | "Right"; count: number };

export class TerminalWheel {
  #previous = "";
  #remainder = 0;

  route(
    event: Pick<WheelEvent, "deltaMode" | "deltaX" | "deltaY">,
    frame: { appMouse: boolean; altScreen: boolean },
    inHistory: boolean,
    cellHeight: number,
    rows: number,
  ): WheelAction | undefined {
    const kind = inHistory ? "history" : frame.appMouse ? "mouse" : frame.altScreen ? "keys" : "history";
    const horizontal = kind === "keys" && Math.abs(event.deltaX) > Math.abs(event.deltaY);
    const delta = horizontal ? event.deltaX : event.deltaY;
    if (!delta) return;
    const units = event.deltaMode === 1 ? delta : event.deltaMode === 2 ? delta * rows : delta / cellHeight;
    if (kind === "history") {
      // The reading position is local: keep the exact amount, fractions included.
      this.#previous = "";
      this.#remainder = 0;
      return { kind, lines: -Math.max(-rows * 3, Math.min(rows * 3, units)) };
    }
    const direction = `${kind}:${horizontal}:${Math.sign(units)}`;
    if (direction !== this.#previous) this.#remainder = 0;
    this.#previous = direction;
    this.#remainder += Math.abs(units);
    const count = Math.min(32, Math.floor(this.#remainder));
    this.#remainder %= 1;
    if (!count) return;
    switch (kind) {
      case "mouse":
        return { kind, action: delta < 0 ? "wheelup" : "wheeldown", count };
      case "keys":
        return { kind, key: horizontal ? delta < 0 ? "Left" : "Right" : delta < 0 ? "Up" : "Down", count };
    }
  }
}

/**
 * Eases wheel travel into the history view over a few frames instead of jumping a
 * whole notch at once. A notch still travels its full distance.
 */
export class HistoryGlide {
  #remaining = 0;
  #last = 0;

  get active(): boolean {
    return this.#remaining !== 0;
  }

  add(lines: number): void {
    // A reversal drops what was left of the other direction.
    if (Math.sign(lines) !== Math.sign(this.#remaining)) this.#remaining = 0;
    this.#remaining += lines;
  }

  stop(): void {
    this.#remaining = 0;
    this.#last = 0;
  }

  /** The part to apply at `now` (ms); about 90% of the rest within 100 ms. */
  step(now: number): number {
    const elapsed = this.#last ? Math.min(100, now - this.#last) : 16;
    this.#last = now;
    const part = Math.abs(this.#remaining) < 0.02 ? this.#remaining : this.#remaining * (1 - Math.exp(-elapsed / 43));
    this.#remaining -= part;
    if (!this.#remaining) this.#last = 0;
    return part;
  }
}
