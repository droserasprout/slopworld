import { create } from "@bufbuild/protobuf";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TerminalFeed } from "../src/hub/terminal";
import { Value } from "../src/hub/value";
import { ScreenViewSchema } from "../src/protocol/gen/slopworld_pb";
import { type Frame, toFrame } from "../src/terminal/frames";
import type { MenuItem } from "../src/ui/kit/overlay";

const openMenu = vi.hoisted(() => vi.fn());
vi.mock("../src/ui/kit/overlay", () => ({ openMenu }));

import { TerminalPointer } from "../src/views/terminal/pointer";

const CELL = { width: 10, height: 20 };

const page = (lines: string[], props: Record<string, unknown> = {}): Frame =>
  toFrame(
    create(ScreenViewSchema, {
      name: "agent",
      seq: 1n,
      cols: 20,
      rows: lines.length,
      off: 0,
      ...props,
    }),
    lines,
  );

function setupPane(shown: () => Frame | null, feed: () => unknown, rows: number) {
  const captured = new Set<number>();
  const pane = {
    host: () => ({
      setPointerCapture: (id: number) => captured.add(id),
      hasPointerCapture: (id: number) => captured.has(id),
      releasePointerCapture: (id: number) => captured.delete(id),
    }),
    canvas: () => ({
      getBoundingClientRect: () => ({ left: 0, top: 0, right: 200, bottom: rows * CELL.height }),
    }),
    renderer: () => ({ metrics: CELL, dpr: 1 }),
    feed,
    shown,
    schedule: vi.fn(),
    focus: vi.fn(),
    swipe: vi.fn(),
    sendText: vi.fn(),
    paste: vi.fn(),
    copy: vi.fn(),
    openUrl: vi.fn(),
    openPath: vi.fn(),
    mayNameCard: vi.fn((key: string) => key.startsWith("SW-")),
    cardTip: vi.fn((key: string) => (key === "SW-12" ? "SW-12 Title" : undefined)),
    openCard: vi.fn(),
    hover: vi.fn(),
    menu: vi.fn((_parts: Record<string, unknown>): MenuItem[] => []),
    bubble: vi.fn(),
    platform: "browser",
  };
  const pointer = new TerminalPointer(pane as unknown as ConstructorParameters<typeof TerminalPointer>[0]);
  return { pointer, pane, captured };
}

function setup(lines = ["hello world", "second line", "", ""], props: Record<string, unknown> = {}) {
  let frame: Frame | null = page(lines, props);
  const feed = {
    historyOff: 0,
    lastShift: undefined as number | undefined,
    live: new Value<Frame | null>(frame),
    history: new Value<Frame | null>(null),
    reset: new Value(0),
    mouse: vi.fn((_action: string, _col: number, _row: number) => true),
    scrollBy: vi.fn(),
    historyMax: 0,
    /** By default the buffer is the live screen, at once. */
    collectAll: vi.fn((done: (rows: { first: number; cols: number; lines: readonly string[] } | null) => void) => {
      const live = feed.live.get()!;
      done({ first: 0, cols: live.cols, lines: live.lines });
      return () => undefined;
    }),
  };
  const { pointer, pane, captured } = setupPane(
    () => frame,
    () => feed,
    lines.length,
  );
  return {
    pointer,
    pane,
    feed,
    captured,
    show(next: Frame | null) {
      const previous = frame;
      frame = next;
      pointer.liveChanged(previous, next);
    },
  };
}

/** A pointer event in the middle of a cell. */
const at = (col: number, row: number, props: Record<string, unknown> = {}) =>
  ({
    pointerId: 1,
    pointerType: "mouse",
    button: 0,
    clientX: col * CELL.width + 5,
    clientY: row * CELL.height + 10,
    timeStamp: 1000,
    preventDefault: () => {},
    ...props,
  }) as unknown as PointerEvent;
const touch = (col: number, row: number, props: Record<string, unknown> = {}) =>
  at(col, row, { pointerType: "touch", ...props });

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("HTMLButtonElement", class {});
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.resetAllMocks();
});

function drag(pointer: TerminalPointer, from: [number, number], to: [number, number], props = {}) {
  pointer.down(at(...from, props));
  pointer.move(at(...to, props));
  pointer.up(at(...to, props));
}

describe("terminal cells", () => {
  it("stay inside the grid, and follow a history view drawn between lines", () => {
    const { pointer } = setup();
    expect(pointer.cellAt({ clientX: -50, clientY: -50 }, page(["", ""]))).toEqual({ col: 0, row: 0 });
    expect(pointer.cellAt({ clientX: 999, clientY: 999 }, page(["", ""]))).toEqual({ col: 19, row: 1 });
    const lifted = { ...page(["", "", ""]), shift: 0.5 };
    expect(pointer.cellAt({ clientX: 5, clientY: 15 }, lifted).row).toBe(1);
  });
});

/** A real feed wired to the pointer as TerminalView wires it; `cached` is the pane's last screen. */
function wiredFeed(cached: Frame | null = null) {
  const feed = new TerminalFeed(
    "agent",
    () => true,
    { setTimeout: () => 0, clearTimeout: () => {} },
    () => undefined,
  );
  const { pointer, pane } = setupPane(
    () => feed.history.get() ?? feed.live.get() ?? cached,
    () => feed,
    2,
  );
  let previous = feed.live.get();
  feed.live.subscribe((frame) => {
    pointer.liveChanged(previous, frame);
    previous = frame;
  });
  feed.history.subscribe((frame) => pointer.historyChanged(frame));
  feed.reset.subscribe(() => pointer.streamReset());
  return { feed, pointer, pane };
}

describe("mouse selection", () => {
  it("publishes a drag as the primary selection and copies it on request", () => {
    const { pointer, pane, captured } = setup();
    pointer.down(at(0, 0));
    expect(captured).toEqual(new Set([1]));
    pointer.move(at(4, 0));
    pointer.up(at(4, 0));
    expect(captured.size).toBe(0);
    expect(pane.copy.mock.calls).toEqual([["hello", "primary"]]);
    expect(pointer.copy()).toBe(true);
    expect(pane.copy).toHaveBeenLastCalledWith("hello", "clipboard");
  });

  // At shift 0.04 the 0.8px lift is painted as 1px, so the bottom row starts at y=39.
  it.each([
    { shift: 0.5, startY: 39, text: "thir" },
    { shift: 0.5, startY: 25, text: "second\nthir" },
    { shift: 0.04, startY: 39, text: "thir" },
    { shift: 0.04, startY: 25, text: "second\nthir" },
  ])("copies a drag from y=$startY to the partial bottom row at shift $shift", ({ shift, startY, text }) => {
    const { pointer, pane, show } = setup(["first", "second"]);
    const shown = { ...page(["first", "second"], { off: 2 }), shift, below: "third" };
    show(shown);
    pointer.down(at(0, 0, { clientY: startY }));
    pointer.move(at(3, 0, { clientY: 39 }));
    pointer.up(at(3, 0, { clientY: 39 }));

    expect(pointer.copy()).toBe(true);
    expect(pane.copy.mock.calls).toEqual([
      [text, "primary"],
      [text, "clipboard"],
    ]);
    expect(pointer.range(0)).toEqual({ start: 0, end: 4 });
    pointer.historyChanged({ ...shown, below: "changed" });
    expect(pointer.copy()).toBe(false);
  });

  it("copies nothing after a plain click, which also drops an earlier selection", () => {
    const { pointer, pane } = setup();
    drag(pointer, [0, 0], [4, 0]);
    pane.copy.mockClear();
    drag(pointer, [2, 0], [2, 0], { timeStamp: 5000 });
    expect(pointer.copy()).toBe(false);
    expect(pane.copy).not.toHaveBeenCalled();
  });

  it("takes a word on the second click and the row on the third", () => {
    const { pointer, pane } = setup();
    for (const timeStamp of [1000, 1100, 1200]) drag(pointer, [7, 0], [7, 0], { timeStamp });
    expect(pane.copy.mock.calls.map(([text]) => text)).toEqual(["world", "hello world"]);
    drag(pointer, [7, 0], [7, 0], { timeStamp: 1300 });
    expect(pane.copy).toHaveBeenCalledTimes(2);
  });

  it("does not count slow or distant clicks together", () => {
    const { pointer, pane } = setup();
    drag(pointer, [7, 0], [7, 0], { timeStamp: 1000 });
    drag(pointer, [7, 0], [7, 0], { timeStamp: 1500 });
    drag(pointer, [1, 1], [1, 1], { timeStamp: 1600 });
    expect(pane.copy).not.toHaveBeenCalled();
  });

  it("selects nothing on a double click past the text", () => {
    const { pointer, pane } = setup();
    for (const timeStamp of [1000, 1100]) drag(pointer, [15, 0], [15, 0], { timeStamp });
    expect(pane.copy).not.toHaveBeenCalled();
  });

  it("selects all rows without trailing blank ones", () => {
    const { pointer, pane } = setup();
    pointer.selectAll();
    expect(pane.copy.mock.calls).toEqual([["hello world\nsecond line", "primary"]]);
    expect(pointer.range(1)).toEqual({ start: 0, end: 20 });
  });

  it("selects history with the screen once the feed has every row, and copies then", () => {
    const { pointer, pane, feed } = setup();
    feed.historyMax = 2;
    let collected: (rows: { first: number; cols: number; lines: readonly string[] } | null) => void = () => {};
    const stop = vi.fn();
    feed.collectAll.mockImplementation((done) => {
      collected = done;
      return stop;
    });
    pointer.selectAll();
    // Highlighted at once, from the oldest history row; the text waits for the rows.
    expect(pointer.range(-2)).toEqual({ start: 0, end: 20 });
    expect(pane.copy).not.toHaveBeenCalled();
    // Ctrl+C is taken, not sent to the terminal, and copies when the rows arrive.
    expect(pointer.copy()).toBe(true);
    collected({ first: -2, cols: 20, lines: ["old one", "old two", "hello world", "second line", "", ""] });
    const text = "old one\nold two\nhello world\nsecond line";
    expect(pane.copy.mock.calls).toEqual([
      [text, "primary"],
      [`${text}\n\n`, "clipboard"],
    ]);
    expect(stop).not.toHaveBeenCalled();
  });

  it("falls back to the shown screen when the history rows are lost, and stops waiting on a click", () => {
    const { pointer, pane, feed } = setup();
    feed.historyMax = 2;
    const waits: ((rows: null) => void)[] = [];
    const stop = vi.fn();
    feed.collectAll.mockImplementation((done) => {
      waits.push(done);
      return stop;
    });
    pointer.selectAll();
    waits[0]!(null);
    expect(pane.copy.mock.calls).toEqual([["hello world\nsecond line", "primary"]]);
    expect(pointer.range(-1)).toBeUndefined();
    pointer.selectAll();
    drag(pointer, [0, 0], [0, 0]);
    expect(stop).toHaveBeenCalledOnce();
  });

  it.each([
    { when: "history clears", next: page(["one", "two"], { seq: 2n }), text: "one\ntwo", cols: 20 },
    { when: "the terminal resizes", next: page(["reflowed"], { seq: 2n, cols: 30 }), text: "reflowed", cols: 30 },
    {
      when: "the alternate screen opens",
      next: page(["editor"], { seq: 2n, altScreen: true }),
      text: "editor",
      cols: 20,
    },
    { when: "the feed resets", next: null, text: "one\ntwo", cols: 20 },
  ])("copies the shown screen once when $when during Select All", ({ next, text, cols }) => {
    const { feed, pointer, pane } = wiredFeed();
    feed.receive(page(["one", "two"], { history: 8 }));
    pointer.selectAll();
    expect(pointer.copy()).toBe(true);
    expect(pane.copy).not.toHaveBeenCalled();

    if (next) feed.receive(next);
    else feed.connectionReset();

    expect(pane.copy.mock.calls).toEqual([
      [text, "primary"],
      [text, "clipboard"],
    ]);
    expect(pointer.range(-1)).toBeUndefined();
    expect(pointer.range(0)).toEqual({ start: 0, end: cols });
  });

  it("copies the page where Select All began once, then drops it with the new run's first frame", () => {
    const { feed, pointer, pane } = wiredFeed();
    feed.setRun(1n);
    feed.receive(page(["one", "two"], { history: 8 }));
    pointer.selectAll();
    expect(pointer.copy()).toBe(true);

    feed.setRun(2n);
    expect(pane.copy.mock.calls).toEqual([
      ["one\ntwo", "primary"],
      ["one\ntwo", "clipboard"],
    ]);

    feed.receive(page(["new", "run"], { seq: 1n }));
    expect(pointer.range(0)).toBeUndefined();
    expect(pointer.copy()).toBe(false);
    expect(pane.copy).toHaveBeenCalledTimes(2);
  });

  it("copies the page where Select All began, not the pane's cached screen, when the feed drops its frame", () => {
    const cached = page(["cached", "screen"]);
    const { feed, pointer, pane } = wiredFeed(cached);
    feed.receive(page(["one", "two"], { history: 8 }));
    pointer.selectAll();
    expect(pointer.copy()).toBe(true);

    feed.connectionReset(false);
    expect(pane.copy.mock.calls).toEqual([
      ["one\ntwo", "primary"],
      ["one\ntwo", "clipboard"],
    ]);
  });

  it("pastes the primary selection on a middle click", () => {
    const { pointer, pane } = setup();
    pointer.down(at(0, 0, { button: 1 }));
    expect(pane.paste).toHaveBeenCalledWith("primary");
  });

  it("ignores another pointer and presses on buttons", () => {
    const { pointer, captured } = setup();
    pointer.down(at(0, 0, { target: new HTMLButtonElement() }));
    expect(captured.size).toBe(0);
    pointer.down(at(0, 0));
    pointer.down(at(0, 0, { pointerId: 2 }));
    pointer.up(at(0, 0, { pointerId: 2 }));
    expect(captured).toEqual(new Set([1]));
  });

  it("scrolls while a drag is held past an edge", () => {
    const { pointer, feed } = setup();
    pointer.down(at(0, 1));
    pointer.move(at(0, -1));
    vi.advanceTimersByTime(100);
    expect(feed.scrollBy.mock.calls).toEqual([[2], [2]]);
    pointer.move(at(0, 9));
    vi.advanceTimersByTime(50);
    expect(feed.scrollBy).toHaveBeenLastCalledWith(-2);
    pointer.move(at(0, 2));
    feed.scrollBy.mockClear();
    vi.advanceTimersByTime(500);
    expect(feed.scrollBy).not.toHaveBeenCalled();
    pointer.up(at(0, 2));
  });
});

describe("a selection over changing output", () => {
  it("moves with the rows that scroll", () => {
    const { pointer, pane, feed, show } = setup(["one", "two", "three"]);
    drag(pointer, [0, 1], [2, 1]);
    feed.lastShift = 1;
    show(page(["two", "three", "four"], { history: 1 }));
    expect(pointer.range(0)).toEqual({ start: 0, end: 3 });
    pointer.copy();
    expect(pane.copy).toHaveBeenLastCalledWith("two", "clipboard");
  });

  it.each([
    ["its rows change", page(["edited", "two", "three"])],
    ["the grid changes", page(["one", "two", "three"], { cols: 30 })],
    ["the alternate screen opens", page(["one", "two", "three"], { altScreen: true })],
  ])("is dropped when %s", (_, next) => {
    const { pointer, show } = setup(["one", "two", "three"]);
    drag(pointer, [0, 0], [2, 0]);
    show(next);
    expect(pointer.copy()).toBe(false);
  });

  it("survives changes to other rows", () => {
    const { pointer, show } = setup(["one", "two", "three"]);
    drag(pointer, [0, 0], [2, 0]);
    show(page(["one", "two", "edited"]));
    expect(pointer.copy()).toBe(true);
  });

  it("extends into history while the button is down, and drops on rewritten history", () => {
    const { pointer, pane } = setup(["one", "two", "three"]);
    pointer.down(at(2, 1));
    pointer.move(at(0, 0));
    pointer.historyChanged(page(["zero", "one", "two"], { off: 1, history: 1 }));
    pointer.up(at(0, 0));
    expect(pointer.copy()).toBe(true);
    expect(pane.copy).toHaveBeenLastCalledWith(expect.stringContaining("one"), "clipboard");
    pointer.historyChanged(page(["other", "edited", "two"], { off: 1, history: 1 }));
    expect(pointer.copy()).toBe(false);
  });
});

describe("a mouse-reading application", () => {
  const app = { appMouse: true, appDrag: true };

  it("gets a press, its drags and one release", () => {
    const { pointer, pane, feed } = setup(undefined, app);
    pointer.down(at(1, 1));
    pointer.move(at(1, 1));
    pointer.move(at(3, 1));
    pointer.up(at(4, 1));
    expect(feed.mouse.mock.calls).toEqual([
      ["press", 1, 1],
      ["drag", 3, 1],
      ["release", 4, 1],
    ]);
    expect(pane.copy).not.toHaveBeenCalled();
  });

  it("gets a release and loses the drag when it does not read drags", () => {
    const { pointer, pane, feed } = setup(undefined, { appMouse: true, appDrag: false });
    drag(pointer, [0, 0], [4, 0]);
    expect(feed.mouse.mock.calls).toEqual([
      ["press", 0, 0],
      ["release", 0, 0],
    ]);
    expect(pane.copy).toHaveBeenCalledWith("hello", "primary");
  });

  it("sees nothing of a Shift drag or of clicks while reading history", () => {
    const { pointer, feed } = setup(undefined, app);
    drag(pointer, [0, 0], [4, 0], { shiftKey: true });
    feed.historyOff = 5;
    drag(pointer, [0, 0], [4, 0], { timeStamp: 9000 });
    expect(feed.mouse).not.toHaveBeenCalled();
  });

  it("gets the release of a cancelled press, unless the stream itself restarted", () => {
    const { pointer, feed } = setup(undefined, app);
    pointer.down(at(1, 1));
    pointer.cancel();
    expect(feed.mouse).toHaveBeenLastCalledWith("release", 1, 1);
    pointer.down(at(1, 1));
    feed.mouse.mockClear();
    pointer.cancel(false);
    expect(feed.mouse).not.toHaveBeenCalled();
  });
});

describe("links", () => {
  const lines = ["see https://example.org/a", "src/main.ts:12 failed"];
  const wide = { cols: 40 };

  it("open on Ctrl+click before any application sees the click", () => {
    const { pointer, pane, feed } = setup(lines, { ...wide, appMouse: true });
    pointer.down(at(8, 0, { ctrlKey: true }));
    expect(pane.openUrl).toHaveBeenCalledWith("https://example.org/a");
    pointer.down(at(3, 1, { ctrlKey: true }));
    expect(pane.openPath).toHaveBeenCalledWith(
      { session: "agent", path: "src/main.ts", line: 12 },
      expect.any(Number),
      expect.any(Number),
    );
    expect(feed.mouse).not.toHaveBeenCalled();
  });

  it("announce the hovered URL once and its end", () => {
    const { pointer, pane } = setup(lines, wide);
    pointer.move(at(8, 0));
    pointer.move(at(9, 0));
    expect(pane.hover).toHaveBeenCalledTimes(1);
    expect(pane.hover.mock.lastCall![0]).toMatchObject({ tip: expect.stringContaining("https://example.org/a") });
    pointer.move(at(0, 0));
    expect(pane.hover).toHaveBeenLastCalledWith(null);
    pointer.leave();
    expect(pane.hover).toHaveBeenCalledTimes(2);
    pointer.move(at(8, 0));
    pointer.leave();
    expect(pane.hover).toHaveBeenLastCalledWith(null);
  });
});

describe("card keys", () => {
  const lines = ["(SW-12): SW-99 UTF-8", "notes/SW-12.md", "aSW-12b SW-12's"];

  it("open on Ctrl+click when their prefix is a board's, and leave other clicks to the application", () => {
    const { pointer, pane, feed } = setup(lines, { cols: 40, appMouse: true });
    pointer.down(at(2, 0, { ctrlKey: true }));
    pointer.down(at(10, 0, { ctrlKey: true }));
    pointer.down(at(9, 2, { ctrlKey: true }));
    expect(pane.openCard.mock.calls).toEqual([["SW-12"], ["SW-99"], ["SW-12"]]);
    // Inside a file name, the path wins.
    pointer.down(at(8, 1, { ctrlKey: true }));
    expect(pane.openPath).toHaveBeenCalledTimes(1);
    expect(feed.mouse).not.toHaveBeenCalled();
    pointer.down(at(16, 0, { ctrlKey: true }));
    expect(pane.openCard).toHaveBeenCalledTimes(3);
    expect(feed.mouse).toHaveBeenCalledTimes(1);
  });

  it("underline on hover only for a known card outside a path", () => {
    const { pointer, pane } = setup(lines, { cols: 40 });
    pointer.move(at(2, 0));
    expect(pane.hover.mock.lastCall![0]).toEqual({ tip: "SW-12 Title", spans: [{ row: 0, start: 1, end: 6 }] });
    pointer.move(at(10, 0));
    expect(pane.hover).toHaveBeenLastCalledWith(null);
    pointer.move(at(8, 1));
    pointer.move(at(2, 2));
    expect(pane.hover).toHaveBeenCalledTimes(2);
  });
});

describe("touch", () => {
  it("focuses on a tap, not on a press", () => {
    const { pointer, pane, feed } = setup(undefined, { appMouse: true });
    pointer.down(touch(2, 1));
    expect(pane.focus).not.toHaveBeenCalled();
    pointer.up(touch(2, 1));
    expect(pane.focus).toHaveBeenCalledTimes(1);
    expect(feed.mouse.mock.calls).toEqual([
      ["press", 2, 1],
      ["release", 2, 1],
    ]);
  });

  it("scrolls with the finger past the slop", () => {
    const { pointer, pane } = setup();
    pointer.down(touch(2, 2));
    pointer.move(touch(2, 2, { clientY: 47 }));
    expect(pane.swipe).not.toHaveBeenCalled();
    pointer.move(touch(2, 2, { clientY: 30 }));
    expect(pane.swipe).toHaveBeenCalledWith(expect.anything(), 20);
    vi.advanceTimersByTime(1000);
    pointer.up(touch(2, 2, { clientY: 30 }));
    expect(pane.bubble).not.toHaveBeenCalled();
    expect(pane.focus).not.toHaveBeenCalled();
  });

  it("selects after a hold: a word, then as far as the finger drags", () => {
    const { pointer, pane } = setup();
    pointer.down(touch(1, 0));
    vi.advanceTimersByTime(500);
    expect(pane.bubble).toHaveBeenLastCalledWith(expect.objectContaining({ kind: "hold" }));
    pointer.up(touch(1, 0));
    pointer.touchSelect();
    expect(pane.copy).toHaveBeenLastCalledWith("hello", "primary");
    expect(pane.bubble).toHaveBeenLastCalledWith(expect.objectContaining({ kind: "selected" }));
    pointer.down(touch(1, 0));
    pointer.move(touch(8, 0));
    expect(pane.bubble).toHaveBeenLastCalledWith(null);
    pointer.up(touch(8, 0));
    expect(pane.swipe).not.toHaveBeenCalled();
    expect(pane.copy).toHaveBeenLastCalledWith("hello world", "primary");
    pointer.touchCopy();
    expect(pane.copy).toHaveBeenLastCalledWith("hello world", "clipboard");
    expect(pane.bubble).toHaveBeenLastCalledWith(null);
  });

  it("ends selection with a tap", () => {
    const { pointer } = setup();
    pointer.down(touch(1, 0));
    vi.advanceTimersByTime(500);
    pointer.up(touch(1, 0));
    pointer.touchSelect();
    pointer.down(touch(1, 1));
    pointer.up(touch(1, 1));
    expect(pointer.copy()).toBe(false);
  });

  it("opens the menu from the bubble without taking focus, not from the browser's long press", () => {
    const { pointer, pane } = setup();
    pointer.down(touch(1, 0));
    vi.advanceTimersByTime(500);
    pointer.up(touch(1, 0));
    pointer.menu(at(1, 0, { timeStamp: 1500 }));
    expect(openMenu).not.toHaveBeenCalled();
    pointer.touchMenu();
    expect(openMenu).toHaveBeenCalledWith(15, 10, [], { keepFocus: true });
    expect(pane.focus).not.toHaveBeenCalled();
  });
});

describe("the context menu", () => {
  it("gets the URL and the selection, and drops actions from a restarted stream", () => {
    const { pointer, pane, feed } = setup(["see https://example.org/a"], { cols: 40 });
    drag(pointer, [0, 0], [2, 0]);
    pointer.menu(at(8, 0, { timeStamp: 9000 }));
    const parts = pane.menu.mock.lastCall![0] as unknown as {
      current(run: () => void): () => void;
      copySelection(): void;
    };
    expect(parts).toMatchObject({ url: "https://example.org/a", selection: "see" });
    parts.copySelection();
    expect(pane.copy).toHaveBeenLastCalledWith("see", "clipboard");
    const run = vi.fn();
    const guarded = parts.current(run);
    guarded();
    feed.reset.set(1);
    guarded();
    expect(run).toHaveBeenCalledTimes(1);
  });
});
