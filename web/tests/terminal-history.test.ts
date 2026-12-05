import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { anchorShift, TerminalFeed } from "../src/hub/terminal";
import { ScreenViewSchema } from "../src/protocol/gen/slopworld_pb";
import type { ClientPayload } from "../src/protocol/wire";
import { toFrame } from "../src/terminal/frames";
import { liveShift, verticalShift } from "../src/terminal/historyRows";
import { beforeProseDash, pathAt, resolveProjectPath } from "../src/terminal/pathScan";
import { Selection } from "../src/terminal/selection";

const view = (lines: string[], props = {}) => toFrame(create(ScreenViewSchema, {
  name: "agent", seq: 1n, cols: 20, rows: lines.length, history: 0, lines, ...props,
}), lines);

describe("path scan (PathScan)", () => {
  it("trims wrappers and prose punctuation and reads line and column suffixes", () => {
    expect(pathAt("(src/a.rs:12:5),", 3)).toEqual({ path: "src/a.rs", line: 12 });
    expect(pathAt("see ./run.sh.", 6)).toEqual({ path: "./run.sh", line: 0 });
    expect(pathAt("Cargo.toml", 0)).toEqual({ path: "Cargo.toml", line: 0 });
    expect(pathAt("x=/etc/hosts", 4)).toEqual({ path: "/etc/hosts", line: 0 });
  });

  it("rejects words, a bare root and URLs", () => {
    expect(pathAt("hello world", 2)).toBeUndefined();
    expect(pathAt(" / ", 1)).toBeUndefined();
    expect(pathAt("https://a.org/b", 9)).toBeUndefined();
  });

  it("offers the name before a prose dash only after an extension", () => {
    expect(beforeProseDash("main.rs—then")).toBe("main.rs");
    expect(beforeProseDash("well—known")).toBeUndefined();
  });

  it("resolves against the terminal directory and stays inside the checkout", () => {
    expect(resolveProjectPath("/w/p", "/w/p/src", "../README.md")).toBe("/w/p/README.md");
    expect(resolveProjectPath("/w/p", "/w/p/src", "lib.rs")).toBe("/w/p/src/lib.rs");
    expect(resolveProjectPath("/w/p", undefined, "/w/p/a")).toBe("/w/p/a");
    expect(resolveProjectPath("/w/p", "/w/p", "../other/a")).toBeUndefined();
    expect(resolveProjectPath("/w/p", "/w/p", ".")).toBeUndefined();
  });
});

describe("word selection (TerminalColumns.WordRange)", () => {
  it("takes a word, or only the run of the same symbol", () => {
    const frame = view(["ab--cd..ef  "]);
    const word = (col: number) => {
      const selection = new Selection(frame, { col, row: 0 }, "word");
      return selection.copy();
    };
    expect(word(0)).toBe("ab");
    expect(word(2)).toBe("--");
    expect(word(6)).toBe("..");
    expect(word(9)).toBe("ef");
  });
});

describe("live scroll detection (ScreenBuf.LiveShift)", () => {
  const live = (lines: string[], props = {}) => view(lines, { rows: lines.length, cy: lines.length - 1, ...props });

  it("trusts history growth below the limit, even when rows look shifted", () => {
    const before = live(["a", "b", "c", "d"], { history: 5 });
    expect(liveShift(before, live(["b", "c", "d", "e"], { history: 6, seq: 2n }), 100)).toBe(1);
    expect(liveShift(before, live(["b", "c", "d", "e"], { history: 5, seq: 2n }), 100)).toBe(0);
  });

  it("finds the scroll from row overlap once the scrollback is full, and not on a repaint", () => {
    const before = live(["a", "b", "c", "d"], { history: 100 });
    expect(liveShift(before, live(["c", "d", "e", "f"], { history: 100, seq: 2n }), 100)).toBe(2);
    // A spinner rewriting the bottom row is not a scroll.
    expect(liveShift(before, live(["a", "b", "c", "x"], { history: 100, seq: 2n }), 100)).toBe(0);
    // A whole-screen burst leaves no overlap to measure.
    expect(verticalShift(["a", "b", "c", "d"], ["e", "f", "g", "h"], 4, 4, 3)).toBe(0);
  });
});

describe("history view (TerminalPanel.Scrolling)", () => {
  function setup(history = 30, rows = 4, limit = 1000) {
    const sent: ClientPayload[] = [];
    const feed = new TerminalFeed("agent", (message) => { sent.push(message); return true; }, {
      setTimeout: () => 0,
      clearTimeout: () => {},
    }, () => limit);
    let seq = 1n;
    let total = history;
    let screen = Array.from({ length: rows }, (_, i) => `l${history + i}`);
    // Lines are named by their index from the top of all output: history then screen.
    const showLive = () => feed.receive(view(screen, { history: Math.min(total, limit), rows, seq, cy: rows - 1 }));
    showLive();
    const scrolls = () => sent.flatMap((message) => message?.case === "scroll" ? [message.value as { off: number; requestId: bigint }] : []);
    const last = () => scrolls().at(-1)!;
    // A capture at `off`, taken now: rows from `off` lines above the screen's top.
    const reply = (request = last()) => {
      const top = total - request.off;
      feed.receive(view(Array.from({ length: rows }, (_, i) => `l${top + i}`),
        { history: Math.min(total, limit), rows, off: request.off, requestId: request.requestId, seq }));
    };
    const output = (lines: number) => {
      seq++;
      total += lines;
      screen = Array.from({ length: rows }, (_, i) => `l${total + i}`);
      showLive();
    };
    const repaint = () => {
      seq++;
      screen = [...screen.slice(0, -1), `spinner${seq}`];
      showLive();
    };
    return { feed, scrolls, last, reply, output, repaint };
  }

  it("warms one window above a live screen once, so the first scroll is local", () => {
    const { feed, scrolls, reply, output } = setup();
    expect(scrolls()).toEqual([expect.objectContaining({ off: 2 })]);
    reply();
    output(0);
    expect(scrolls()).toHaveLength(1);
    feed.scrollBy(1.5);
    const shown = feed.history.get()!;
    expect(shown.off).toBe(2);
    expect(shown.shift).toBeCloseTo(0.5);
    expect(shown.lines).toEqual(["l28", "l29", "l30", "l31"]);
    expect(shown.below).toBe("l32");
  });

  it("asks for the hole first, then prefetches ahead with a few captures in flight", () => {
    const { feed, scrolls, reply } = setup();
    reply();
    feed.scrollBy(10);
    // Lookahead on half-screen boundaries above the view, three requests at a time.
    expect(scrolls().slice(1).map((request) => request.off)).toEqual([10, 12, 14]);
    reply(scrolls()[1]);
    expect(feed.history.get()?.lines).toEqual(["l20", "l21", "l22", "l23"]);
    // Each reply frees a slot for the next window ahead.
    expect(scrolls().at(-1)!.off).toBe(16);
    reply(scrolls()[2]);
    expect(scrolls().at(-1)!.off).toBe(18);
  });

  it("keeps rows through repaints at a full scrollback and follows real scrolls", () => {
    const { feed, reply, repaint, output, scrolls } = setup(100, 4, 100);
    reply();
    feed.scrollBy(2);
    expect(feed.history.get()!.lines).toEqual(["l98", "l99", "l100", "l101"]);
    output(1);
    // One line scrolled in while history stayed at the limit: same text on screen.
    expect(feed.position).toBe(3);
    expect(feed.history.get()?.lines.slice(0, 2)).toEqual(["l98", "l99"]);
    const requests = scrolls().length;
    repaint();
    repaint();
    // Spinner frames neither drop the rows nor move the reader.
    expect(feed.position).toBe(3);
    expect(feed.history.get()?.lines.slice(0, 2)).toEqual(["l98", "l99"]);
    expect(scrolls().length).toBeLessThanOrEqual(requests + 1);
  });

  it("forgets rows on reflow", () => {
    const { feed, reply } = setup();
    reply();
    feed.resize({ cols: 30, rows: 4 });
    feed.receive(view(["a", "b", "c", "d"], { history: 30, rows: 4, cols: 30, seq: 5n }));
    feed.scrollBy(1);
    expect(feed.history.get()).toBeNull();
  });
});

describe("history restore on reopen (TerminalHistoryRestore)", () => {
  const frame = (props: { seq?: bigint; history?: number; cols?: number; altScreen?: boolean } = {}) =>
    view(["a", "b"], { seq: 5n, history: 40, cols: 20, ...props });
  const anchor = { runId: 2n, cols: 20, rows: 2, altScreen: false, seq: 5n, history: 40, position: 7, view: null };
  const feed = () => {
    const sent: ClientPayload[] = [];
    const terminal = new TerminalFeed("agent", (message) => { sent.push(message); return true; },
      { setTimeout: () => 0, clearTimeout: () => {} }, () => 1000);
    terminal.setRun(2n);
    return { terminal, sent };
  };

  it("keeps the anchor for the same frame and moves it by the rows that scrolled in", () => {
    expect(anchorShift(anchor, 2n, frame())).toBe(0);
    expect(anchorShift(anchor, 2n, frame({ seq: 9n, history: 43 }))).toBe(3);
  });

  it("drops the anchor for another run, size, screen or lost history", () => {
    expect(anchorShift(anchor, 3n, frame())).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ cols: 30 }))).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ altScreen: true }))).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ history: 41 }))).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ seq: 9n, history: 10 }))).toBeUndefined();
  });

  it("reopens at the saved position and holds the size until the frame decides", () => {
    const { terminal, sent } = feed();
    terminal.restoreAnchor(anchor);
    terminal.resize({ cols: 20, rows: 2 });
    expect(sent.some((message) => message?.case === "resize")).toBe(false);
    terminal.receive(frame({ seq: 6n, history: 42 }));
    expect(terminal.position).toBe(9);
    expect(sent.some((message) => message?.case === "resize")).toBe(false);
  });

  it("falls back to live and sends the held size when the anchor does not apply", () => {
    const { terminal, sent } = feed();
    terminal.restoreAnchor(anchor);
    terminal.resize({ cols: 30, rows: 2 });
    terminal.receive(frame({ cols: 30 }));
    expect(terminal.position).toBe(0);
    expect(sent.some((message) => message?.case === "resize")).toBe(true);
  });

  it("forgets a pending anchor on a connection reset", () => {
    const { terminal } = feed();
    terminal.restoreAnchor(anchor);
    terminal.connectionReset(false);
    terminal.receive(frame());
    expect(terminal.position).toBe(0);
  });
});
