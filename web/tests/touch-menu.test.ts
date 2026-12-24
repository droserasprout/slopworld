import { describe, expect, it } from "vitest";
import { type PressClock, TOUCH_MENU_HOLD_MS, TOUCH_MENU_SCOPE, TouchMenuPress } from "../src/platform/touchMenu";

/** A manual clock: timers run only when the test advances time. */
class TestClock implements PressClock {
  now = 0;
  #next = 1;
  readonly #timers = new Map<number, { at: number; run: () => void }>();

  set(run: () => void, ms: number): number {
    const id = this.#next++;
    this.#timers.set(id, { at: this.now + ms, run });
    return id;
  }

  clear(id: number): void {
    this.#timers.delete(id);
  }

  advance(ms: number): void {
    this.now += ms;
    for (const [id, timer] of [...this.#timers].sort((a, b) => a[1].at - b[1].at)) {
      if (timer.at > this.now || !this.#timers.has(id)) continue;
      this.#timers.delete(id);
      timer.run();
    }
  }
}

function recogniser() {
  const clock = new TestClock();
  const opened: [string, number, number][] = [];
  const press = new TouchMenuPress<string>(clock, (target, x, y) => opened.push([target, x, y]));
  return { clock, opened, press };
}

describe("touch long-press menu", () => {
  it("opens the row's menu at the press point after a still hold, once", () => {
    const { clock, opened, press } = recogniser();
    press.down(1, "row", 10, 20);
    clock.advance(TOUCH_MENU_HOLD_MS - 1);
    expect(opened).toEqual([]);
    clock.advance(1);
    expect(opened).toEqual([["row", 10, 20]]);
    clock.advance(TOUCH_MENU_HOLD_MS);
    expect(opened).toHaveLength(1);
  });

  it("swallows the held press's trailing click, then lets the next tap through", () => {
    const { clock, press } = recogniser();
    press.down(1, "row", 0, 0);
    clock.advance(TOUCH_MENU_HOLD_MS);
    press.end(1);
    expect(press.held).toBe(true);
    press.down(2, "row", 0, 0);
    expect(press.held).toBe(false);
  });

  it("stops swallowing shortly after the held press ends, with no further press", () => {
    const { clock, press } = recogniser();
    press.down(1, "row", 0, 0);
    clock.advance(TOUCH_MENU_HOLD_MS);
    press.end(1);
    clock.advance(1000);
    expect(press.held).toBe(false);
  });

  it("is a tap, not a hold, when lifted early", () => {
    const { clock, opened, press } = recogniser();
    press.down(1, "row", 0, 0);
    clock.advance(100);
    press.end(1);
    clock.advance(TOUCH_MENU_HOLD_MS);
    expect(opened).toEqual([]);
    expect(press.held).toBe(false);
  });

  it("is a scroll or drag once the finger moves past the slop", () => {
    const { clock, opened, press } = recogniser();
    press.down(1, "row", 0, 0);
    press.move(1, 3, 3);
    press.move(1, 0, 12);
    clock.advance(TOUCH_MENU_HOLD_MS);
    expect(opened).toEqual([]);
  });

  it("drops a pending hold when the view scrolls or the browser's own menu came first", () => {
    const { clock, opened, press } = recogniser();
    press.down(1, "row", 0, 0);
    expect(press.pending).toBe("row");
    press.cancel();
    expect(press.pending).toBeNull();
    clock.advance(TOUCH_MENU_HOLD_MS);
    expect(opened).toEqual([]);
  });

  it("ignores presses outside its scope and other pointers' moves", () => {
    const { clock, opened, press } = recogniser();
    press.down(1, null, 0, 0);
    clock.advance(TOUCH_MENU_HOLD_MS);
    expect(opened).toEqual([]);
    press.down(2, "row", 0, 0);
    press.move(3, 50, 50);
    press.end(3);
    clock.advance(TOUCH_MENU_HOLD_MS);
    expect(opened).toEqual([["row", 0, 0]]);
  });

  it("covers the run and flow rows", () => {
    const scopes = TOUCH_MENU_SCOPE.split(", ");
    expect(scopes).toContain(".runs-list");
    expect(scopes).toContain(".flows-list");
  });
});
