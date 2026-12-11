import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BoardDrag, type DragDrop } from "../src/views/board/boardDrag";

type Listener = (event: unknown) => void;

class Events {
  readonly #listeners = new Map<string, Set<Listener>>();
  addEventListener(type: string, listener: Listener): void {
    const set = this.#listeners.get(type) ?? new Set();
    this.#listeners.set(type, set.add(listener));
  }
  removeEventListener(type: string, listener: Listener): void {
    this.#listeners.get(type)?.delete(listener);
  }
  emit(type: string, event: object = {}): void {
    for (const listener of [...(this.#listeners.get(type) ?? [])]) listener(event);
  }
  get count(): number {
    return [...this.#listeners.values()].reduce((sum, set) => sum + set.size, 0);
  }
}

/** A box on screen; scrolling it is recorded and clamped like an element's. */
class Box extends Events {
  scrollLeft = 0;
  scrollTop = 0;
  children: Box[] = [];
  cards: Box | undefined;
  constructor(
    readonly rect: { left: number; top: number; width: number; height: number },
    readonly dataset: Record<string, string> = {},
  ) {
    super();
  }
  getBoundingClientRect() {
    const { left, top, width, height } = this.rect;
    return { left, top, width, height, right: left + width, bottom: top + height };
  }
  querySelectorAll(): Box[] {
    return this.children;
  }
  querySelector(selector: string): Box | undefined {
    const id = /data-column="([^"]+)"/.exec(selector)?.[1];
    return this.children.find(({ dataset }) => dataset.column === id)?.cards;
  }
}

const card = (id: string, left: number, top: number) => new Box({ left, top, width: 100, height: 40 }, { card: id });
function column(id: string, left: number, cards: Box[] = []): Box {
  const box = new Box({ left, top: 0, width: 100, height: 600 }, { column: id });
  box.children = cards;
  box.cards = new Box({ left, top: 0, width: 100, height: 600 });
  return box;
}

let window: Events;
let frames: ((now: number) => void)[];
let lists: Box;
let a: Box;

beforeEach(() => {
  vi.useFakeTimers();
  window = new Events();
  frames = [];
  vi.stubGlobal("window", window);
  vi.stubGlobal("CSS", { escape: (value: string) => value });
  vi.stubGlobal("requestAnimationFrame", (frame: (now: number) => void) => frames.push(frame));
  vi.stubGlobal("cancelAnimationFrame", () => {
    frames = [];
  });
  // todo: a (0–40), b (100–140), c (200–240); done: empty.
  a = card("a", 0, 0);
  lists = new Box({ left: 0, top: 0, width: 600, height: 600 });
  lists.children = [column("todo", 0, [a, card("b", 0, 100), card("c", 0, 200)]), column("done", 200)];
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function board(group?: (kind: string, id: string) => readonly string[]) {
  const clicks: unknown[][] = [];
  const drops: DragDrop[] = [];
  const drag = new BoardDrag(
    () => lists as unknown as HTMLElement,
    (...args) => clicks.push(args),
    (drop) => drops.push(drop),
    group,
  );
  return { drag, clicks, drops };
}

const at = (x: number, y: number, extra: object = {}) => ({
  button: 0,
  pointerId: 1,
  pointerType: "mouse",
  clientX: x,
  clientY: y,
  ctrlKey: false,
  metaKey: false,
  ...extra,
});
const touch = { pointerType: "touch" };

function press(drag: BoardDrag, event = at(10, 10), draggable = true, kind: "card" | "column" = "card", id = "a") {
  drag.press(event as unknown as PointerEvent, kind, id, a as unknown as HTMLElement, draggable);
}

describe("board presses", () => {
  it("is a click until the mouse travels, and Ctrl or Cmd toggles", () => {
    const { drag, clicks, drops } = board();
    press(drag);
    window.emit("pointermove", at(13, 13));
    expect(drag.active).toBe(false);
    window.emit("pointerup", at(13, 13));
    press(drag);
    window.emit("pointerup", at(10, 10, { metaKey: true }));
    expect(clicks).toEqual([
      ["card", "a", false],
      ["card", "a", true],
    ]);
    expect(drops).toEqual([]);
    expect(drag.suppressClick()).toBe(false);
    expect(window.count).toBe(0);
  });

  it("ignores other buttons, other pointers and a second press", () => {
    const { drag, clicks } = board();
    press(drag, at(10, 10, { button: 2 }));
    expect(window.count).toBe(0);
    press(drag);
    press(drag, at(10, 10, { pointerId: 2 }), true, "card", "b");
    window.emit("pointermove", at(300, 300, { pointerId: 2 }));
    window.emit("pointerup", at(10, 10, { pointerId: 2 }));
    expect(drag.active).toBe(false);
    window.emit("pointerup", at(10, 10));
    expect(clicks).toEqual([["card", "a", false]]);
  });

  it("stays a click on a read-only board", () => {
    const { drag, clicks, drops } = board();
    press(drag, at(10, 10), false);
    window.emit("pointermove", at(300, 10));
    expect(drag.active).toBe(false);
    window.emit("pointerup", at(300, 10));
    expect(clicks).toHaveLength(1);
    expect(drops).toEqual([]);
  });
});

describe("board drags", () => {
  it("drops a card before the one below the pointer, or at the end", () => {
    const { drag, clicks, drops } = board();
    press(drag);
    window.emit("pointermove", at(10, 150));
    expect(drag.state.get()).toMatchObject({ column: "todo", before: "c", offsetX: 10, offsetY: 10 });
    window.emit("pointerup", at(10, 400));
    press(drag);
    window.emit("pointermove", at(500, 10));
    window.emit("pointerup", at(500, 10));
    expect(drops).toEqual([
      { kind: "card", id: "a", group: ["a"], column: "todo", before: "" },
      { kind: "card", id: "a", group: ["a"], column: "done", before: "" },
    ]);
    expect(clicks).toEqual([]);
  });

  it("carries the selection and never drops before a card that travels", () => {
    const { drag, drops } = board(() => ["a", "b"]);
    press(drag);
    window.emit("pointermove", at(10, 90));
    window.emit("pointerup", at(10, 90));
    expect(drops).toEqual([{ kind: "card", id: "a", group: ["a", "b"], column: "todo", before: "c" }]);
  });

  it("orders lists by their middles and skips the dragged one", () => {
    const { drag, drops } = board(() => ["not", "used"]);
    press(drag, at(10, 10), true, "column", "todo");
    window.emit("pointermove", at(260, 10));
    window.emit("pointerup", at(260, 10));
    press(drag, at(210, 10), true, "column", "done");
    window.emit("pointermove", at(20, 10));
    window.emit("pointerup", at(20, 10));
    expect(drops).toEqual([
      { kind: "column", id: "todo", group: ["todo"], column: "todo", before: "" },
      { kind: "column", id: "done", group: ["done"], column: "done", before: "todo" },
    ]);
  });

  it("drops nothing on a board without lists", () => {
    lists.children = [];
    const { drag, drops } = board();
    press(drag);
    window.emit("pointermove", at(10, 90));
    window.emit("pointerup", at(10, 90));
    expect(drops).toEqual([]);
    expect(drag.active).toBe(false);
  });

  it("swallows only the click that ends the drag", () => {
    const { drag } = board();
    press(drag);
    window.emit("pointermove", at(10, 90));
    window.emit("pointerup", at(10, 90));
    expect(drag.suppressClick()).toBe(true);
    vi.advanceTimersByTime(0);
    expect(drag.suppressClick()).toBe(false);
  });

  it("Escape cancels a drag but not a press", () => {
    const { drag, clicks, drops } = board();
    const escapeKey = { key: "Escape", preventDefault: vi.fn(), stopPropagation: vi.fn() };
    press(drag);
    window.emit("keydown", escapeKey);
    expect(escapeKey.preventDefault).not.toHaveBeenCalled();
    window.emit("pointermove", at(10, 90));
    window.emit("keydown", escapeKey);
    expect(escapeKey.preventDefault).toHaveBeenCalledOnce();
    window.emit("pointerup", at(10, 90));
    expect([clicks, drops, drag.active, window.count]).toEqual([[], [], false, 0]);
  });

  it("a canceled pointer or a vanished card ends the drag without a drop", () => {
    const { drag, drops } = board();
    press(drag);
    window.emit("pointermove", at(10, 90));
    window.emit("pointercancel", at(10, 90, { pointerId: 2 }));
    expect(drag.active).toBe(true);
    window.emit("pointercancel", at(10, 90));
    expect(drag.active).toBe(false);

    press(drag);
    window.emit("pointermove", at(10, 90));
    expect(drag.invalidate(() => true)).toBe(false);
    expect(drag.invalidate((_kind, id) => id !== "a")).toBe(true);
    expect(drag.invalidate(() => false)).toBe(false);
    expect(drops).toEqual([]);
  });
});

describe("touch on the board", () => {
  it("drags after a hold, and holding still is not a tap", () => {
    const { drag, clicks, drops } = board();
    press(drag, at(10, 10, touch));
    vi.advanceTimersByTime(299);
    expect(drag.active).toBe(false);
    vi.advanceTimersByTime(1);
    expect(drag.active).toBe(true);
    window.emit("pointermove", at(10, 150, touch));
    window.emit("pointerup", at(10, 150, touch));
    expect(drops).toMatchObject([{ before: "c" }]);
    expect(clicks).toEqual([]);
  });

  it("a swipe before the hold scrolls: neither a tap nor a drag", () => {
    const { drag, clicks, drops } = board();
    press(drag, at(10, 10, touch));
    window.emit("pointermove", at(10, 30, touch));
    vi.advanceTimersByTime(1000);
    window.emit("pointerup", at(10, 30, touch));
    expect([clicks, drops, drag.active]).toEqual([[], [], false]);
  });

  it("stops the page from panning only while a card is held", () => {
    const { drag } = board();
    const area = new Box({ left: 0, top: 0, width: 1, height: 1 });
    const release = drag.holdTouch(area as unknown as HTMLElement);
    const move = { preventDefault: vi.fn() };
    press(drag, at(10, 10, touch));
    area.emit("touchmove", move);
    a.emit("touchmove", move);
    expect(move.preventDefault).not.toHaveBeenCalled();
    vi.advanceTimersByTime(300);
    area.emit("touchmove", move);
    a.emit("touchmove", move);
    expect(move.preventDefault).toHaveBeenCalledTimes(2);
    drag.cancel();
    release();
    expect([area.count, a.count]).toEqual([0, 0]);
  });
});

describe("edge scrolling", () => {
  it("scrolls the board and the list under the pointer, at a bounded step", () => {
    const { drag } = board();
    press(drag);
    window.emit("pointermove", at(590, 590));
    frames.shift()!(performance.now() + 10_000);
    expect(lists.scrollLeft).toBe(45);
    expect(lists.children[1]!.cards!.scrollTop).toBe(45);
    expect(frames).toHaveLength(1);
    drag.cancel();
    expect(frames).toHaveLength(0);
  });

  it("leaves everything still away from the edges", () => {
    const { drag } = board();
    press(drag);
    window.emit("pointermove", at(300, 300));
    frames.shift()!(performance.now() + 1000);
    expect([lists.scrollLeft, lists.children[1]!.cards!.scrollTop]).toEqual([0, 0]);
  });
});
