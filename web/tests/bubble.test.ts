import { describe, expect, it } from "vitest";
import { parseTips } from "../src/app/tips";
import { BubbleSequence, placeBubble } from "../src/ui/kit/bubble";

class FakeClock {
  timers = new Map<number, { callback: () => void; ms: number }>();
  #next = 1;
  setTimeout(callback: () => void, ms: number): unknown {
    const id = this.#next++;
    this.timers.set(id, { callback, ms });
    return id;
  }
  clearTimeout(handle: unknown): void {
    this.timers.delete(handle as number);
  }
  fire(): void {
    const [id, timer] = [...this.timers][0]!;
    this.timers.delete(id);
    timer.callback();
  }
}

describe("persona core bubble", () => {
  it("shows a hint and its followers for three seconds each, then clears", () => {
    const clock = new FakeClock();
    const sequence = new BubbleSequence(clock);
    let n = 0;
    sequence.show("first", { x: 10, y: 500 }, 2, () => `next ${++n}`);
    expect(sequence.shown.get()?.text).toBe("first");
    expect([...clock.timers.values()][0]!.ms).toBe(3000);
    clock.fire();
    expect(sequence.shown.get()?.text).toBe("next 1");
    clock.fire();
    expect(sequence.shown.get()?.text).toBe("next 2");
    clock.fire();
    expect(sequence.shown.get()).toBeUndefined();
    expect(clock.timers.size).toBe(0);
  });

  it("replaces a running sequence and drops its pending timer", () => {
    const clock = new FakeClock();
    const sequence = new BubbleSequence(clock);
    sequence.show("hint", { x: 0, y: 0 }, 3, () => "more");
    sequence.show("replacement", { x: 0, y: 0 });
    expect(clock.timers.size).toBe(1);
    clock.fire();
    expect(sequence.shown.get()).toBeUndefined();
  });

  it("places the bubble above a low anchor and below a high one, inside the window", () => {
    const viewport = { width: 1000, height: 800 };
    expect(placeBubble({ x: 4, y: 790 }, viewport)).toEqual({ left: 8, width: 320, bottom: 22 });
    expect(placeBubble({ x: 990, y: 10 }, viewport)).toEqual({ left: 672, width: 320, top: 22 });
    expect(placeBubble({ x: 100, y: 10 }, { width: 200, height: 800 }).width).toBe(184);
  });

  it("reads tips without headings, blank lines or the sad marker", () => {
    expect(parseTips("# ===> Show\nGentlemen, behold!\n\nThere is no other side. (\n")).toEqual([
      "Gentlemen, behold!",
      "There is no other side.",
    ]);
  });

  it("leaves the sad tips out of the gentle list", () => {
    expect(parseTips("Gentlemen, behold!\nThere is no other side. (\n", { gentle: true })).toEqual([
      "Gentlemen, behold!",
    ]);
  });
});
