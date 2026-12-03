//! Wheel routing. Preserve touchpad magnitudes while bounding a single app report.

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
    const direction = `${kind}:${horizontal}:${Math.sign(units)}`;
    if (direction !== this.#previous) this.#remainder = 0;
    this.#previous = direction;
    this.#remainder += Math.abs(units);
    const count = Math.min(32, Math.floor(this.#remainder));
    this.#remainder %= 1;
    if (!count) return;
    switch (kind) {
      case "history":
        return { kind, lines: delta < 0 ? count : -count };
      case "mouse":
        return { kind, action: delta < 0 ? "wheelup" : "wheeldown", count };
      case "keys":
        return { kind, key: horizontal ? delta < 0 ? "Left" : "Right" : delta < 0 ? "Up" : "Down", count };
    }
  }
}
