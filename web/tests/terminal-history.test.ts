import { create } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { anchorShift, TerminalFeed } from "../src/hub/terminal";
import { ScreenViewSchema } from "../src/protocol/gen/slopworld_pb";
import type { ClientPayload } from "../src/protocol/wire";
import { toFrame } from "../src/terminal/frames";
import { liveShift } from "../src/terminal/historyRows";
import { beforeProseDash, pathAt, resolveProjectPath } from "../src/terminal/pathScan";
import { Selection } from "../src/terminal/selection";

const view = (lines: string[], props = {}) =>
  toFrame(
    create(ScreenViewSchema, {
      name: "agent",
      seq: 1n,
      cols: 20,
      rows: lines.length,
      history: 0,
      lines,
      ...props,
    }),
    lines,
  );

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

  it("takes the daemon's scrolled count, whatever the rows or the extent look like", () => {
    const before = live(["a", "b", "c", "d"], { history: 100, scrolled: 500n });
    // Identical rows at a full scrollback: only the count can tell how far they moved.
    expect(liveShift(before, live(["a", "b", "c", "d"], { history: 100, scrolled: 503n, seq: 2n }))).toBe(3);
    // A repaint that looks like a scroll is not one.
    expect(liveShift(before, live(["b", "c", "d", "e"], { history: 100, scrolled: 500n, seq: 2n }))).toBe(0);
    // A whole-screen burst is measured too.
    expect(liveShift(before, live(["e", "f", "g", "h"], { history: 100, scrolled: 540n, seq: 2n }))).toBe(40);
  });

  it("reads a falling count as lost history", () => {
    const before = live(["a"], { scrolled: 9n });
    expect(liveShift(before, live(["a"], { scrolled: 0n, seq: 2n }))).toBeGreaterThan(1_000_000);
  });
});

describe("history view (TerminalPanel.Scrolling)", () => {
  function setup(history = 30, rows = 4, limit = 1000) {
    const sent: ClientPayload[] = [];
    const feed = new TerminalFeed(
      "agent",
      (message) => {
        sent.push(message);
        return true;
      },
      {
        setTimeout: () => 0,
        clearTimeout: () => {},
      },
      () => limit,
    );
    let seq = 1n;
    let total = history;
    let screen = Array.from({ length: rows }, (_, i) => `l${history + i}`);
    // Lines are named by their index from the top of all output: history then screen.
    const showLive = () =>
      feed.receive(
        view(screen, {
          history: Math.min(total, limit),
          scrolled: BigInt(total),
          rows,
          seq,
          cy: rows - 1,
        }),
      );
    showLive();
    const scrolls = () =>
      sent.flatMap((message) =>
        message?.case === "scroll" ? [message.value as { off: number; requestId: bigint }] : [],
      );
    const last = () => scrolls().at(-1)!;
    // A capture at `off`, taken now: rows from `off` lines above the screen's top.
    // `later` lines of output reached the daemon first but no live frame yet.
    const reply = (request = last(), later = 0) => {
      const top = total + later - request.off;
      feed.receive(
        view(
          Array.from({ length: rows }, (_, i) => `l${top + i}`),
          {
            history: Math.min(total + later, limit),
            scrolled: BigInt(total + later),
            rows,
            off: request.off,
            requestId: request.requestId,
            seq,
          },
        ),
      );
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
    expect(
      scrolls()
        .slice(1)
        .map((request) => request.off),
    ).toEqual([10, 12, 14]);
    reply(scrolls()[1]);
    expect(feed.history.get()?.lines).toEqual(["l20", "l21", "l22", "l23"]);
    // Each reply frees a slot for the next window ahead.
    expect(scrolls().at(-1)!.off).toBe(16);
    reply(scrolls()[2]);
    expect(scrolls().at(-1)!.off).toBe(18);
  });

  it("asks again when a capture no longer fits the screen", () => {
    const { feed, scrolls, reply } = setup();
    reply();
    feed.scrollBy(10);
    const sent = scrolls().length;
    const request = scrolls()[1]!;
    feed.receive(
      view(["x", "y", "z"], { rows: 3, off: request.off, requestId: request.requestId, history: 30, scrolled: 30n }),
    );
    expect(scrolls().length).toBe(sent + 1);
  });

  it("re-asks once for captures that keep missing the screen, then waits for a live frame", () => {
    const { feed, scrolls, reply, output } = setup();
    reply();
    feed.scrollBy(10);
    const misfit = (request: { off: number; requestId: bigint }) =>
      feed.receive(
        view(["x", "y", "z"], { rows: 3, off: request.off, requestId: request.requestId, history: 30, scrolled: 30n }),
      );
    const before = scrolls().length;
    for (let answered = 1; answered < scrolls().length && answered < 50; answered++) misfit(scrolls()[answered]!);
    const asked = scrolls().length - before;
    expect(asked).toBeLessThanOrEqual(1);
    output(0);
    expect(scrolls().length).toBeGreaterThan(before + asked);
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

  it("places a capture taken after output its live sequence has not shown yet", () => {
    const { feed, scrolls, reply } = setup();
    reply();
    feed.scrollBy(10);
    // The daemon parsed 3 more lines before capturing, under the same live sequence:
    // the rows are l23..l26, three lines lower than the request's offset implies.
    const request = scrolls()[1]!;
    reply(request, 3);
    const shown = feed.history.get()?.lines;
    if (shown) expect(shown).toEqual(["l20", "l21", "l22", "l23"]);
    // The rows above are still missing: in-flight captures and a new one fill the view.
    for (const pending of scrolls().slice(2)) reply(pending);
    expect(feed.history.get()?.lines).toEqual(["l20", "l21", "l22", "l23"]);
  });

  it("keeps identical rows in place at a full scrollback", () => {
    const { feed, reply, output } = setup(100, 4, 100);
    reply();
    feed.scrollBy(2);
    output(7);
    // The reader stays on the same text however far identical-looking output moved.
    expect(feed.position).toBe(9);
    expect(feed.history.get()?.lines).toEqual(["l98", "l99", "l100", "l101"]);
  });

  it("pins the shown view while the live rows inside it redraw and scroll", () => {
    const { feed, reply, repaint, output, scrolls } = setup(30, 4);
    reply();
    // Two history rows above two live rows.
    feed.scrollBy(2);
    const pinned = feed.history.get()!.lines;
    expect(pinned).toEqual(["l28", "l29", "l30", "l31"]);
    // A TUI redrawing its live region does not tear the view (TerminalHistory freeze).
    repaint();
    expect(feed.history.get()!.lines).toEqual(pinned);
    output(3);
    expect(feed.position).toBe(5);
    expect(feed.history.get()!.lines).toEqual(pinned);
    // Scrolling builds a fresh view from the rows known now.
    feed.scrollBy(-4);
    for (const request of scrolls().slice(1)) reply(request);
    expect(feed.history.get()!.lines).toEqual(["l32", "l33", "l34", "l35"]);
  });

  it("forgets rows on reflow", () => {
    const { feed, reply } = setup();
    reply();
    feed.resize({ cols: 30, rows: 4 });
    feed.receive(view(["a", "b", "c", "d"], { history: 30, rows: 4, cols: 30, seq: 5n }));
    feed.scrollBy(1);
    expect(feed.history.get()).toBeNull();
  });

  it("a history capture requested before the rows were dropped is discarded and re-requested, not placed in the new history", () => {
    const { feed, scrolls, reply } = setup();
    reply();
    feed.scrollBy(10);
    const stale = scrolls()[1]!;
    expect(stale.off).toBe(10);
    feed.receive(view(["n0", "n1", "n2", "n3"], { history: 20, scrolled: 30n, rows: 4, seq: 9n, cy: 3 }));
    expect(feed.position).toBe(0);
    reply(stale);
    const sent = scrolls().length;
    feed.scrollBy(10);
    expect(feed.history.get()).toBeNull();
    expect(
      scrolls()
        .slice(sent)
        .map((request) => request.off),
    ).toContain(10);
  });
});

describe("whole buffer for Select all (TerminalFeed.collectAll)", () => {
  function setup(history: number, rows = 4) {
    const sent: { off: number; requestId: bigint }[] = [];
    const feed = new TerminalFeed(
      "agent",
      (message) => {
        if (message?.case === "scroll") sent.push(message.value as { off: number; requestId: bigint });
        return true;
      },
      { setTimeout: () => 0, clearTimeout: () => {} },
      () => 1000,
    );
    let total = history;
    let seq = 1n;
    const screen = () => Array.from({ length: rows }, (_, i) => `l${total + i}`);
    const showLive = (props = {}) =>
      feed.receive(view(screen(), { history: total, scrolled: BigInt(total), rows, seq, cy: rows - 1, ...props }));
    showLive();
    let answered = 0;
    /** Answer every capture asked for so far, and those the answers ask for. */
    const answerAll = () => {
      while (answered < sent.length) {
        const request = sent[answered++]!;
        const top = total - request.off;
        const lines = Array.from({ length: rows }, (_, i) => `l${top + i}`);
        feed.receive(
          view(lines, {
            history: total,
            scrolled: BigInt(total),
            rows,
            seq,
            off: request.off,
            requestId: request.requestId,
          }),
        );
      }
    };
    const output = (lines: number) => {
      seq++;
      total += lines;
      showLive();
    };
    return { feed, sent, answerAll, output, showLive };
  }

  const names = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => `l${from + i}`);

  it("fetches the oldest missing rows within the in-flight budget, then hands over history and screen", () => {
    const { feed, sent, answerAll } = setup(10);
    const done = vi.fn();
    feed.collectAll(done);
    // The warm-up window, then the oldest holes.
    expect(sent.map((request) => request.off)).toEqual([2, 10, 6]);
    expect(done).not.toHaveBeenCalled();
    answerAll();
    expect(done.mock.calls).toEqual([[{ first: -10, cols: 20, lines: names(0, 14) }]]);
  });

  it("also fetches rows that scroll in meanwhile", () => {
    const { feed, answerAll, output } = setup(10);
    const done = vi.fn();
    feed.collectAll(done);
    output(3);
    answerAll();
    expect(done.mock.calls).toEqual([[{ first: -13, cols: 20, lines: names(0, 17) }]]);
  });

  it("gives up when the rows are dropped, and a cancel stays quiet", () => {
    const { feed, answerAll, showLive } = setup(10);
    const dropped = vi.fn();
    const cancelled = vi.fn();
    feed.collectAll(dropped);
    feed.collectAll(cancelled)();
    // Cleared history: the rows asked for no longer exist.
    showLive({ history: 0 });
    answerAll();
    expect(dropped.mock.calls).toEqual([[null]]);
    expect(cancelled).not.toHaveBeenCalled();
  });

  it("answers at once on the alternate screen or without history", () => {
    const alt = setup(10);
    alt.showLive({ altScreen: true, history: 0 });
    const done = vi.fn();
    alt.feed.collectAll(done);
    expect(done.mock.calls).toEqual([[{ first: 0, cols: 20, lines: names(10, 14) }]]);
    const empty = setup(0);
    empty.feed.collectAll(done);
    expect(done).toHaveBeenLastCalledWith({ first: 0, cols: 20, lines: names(0, 4) });
  });
});

describe("history restore on reopen (TerminalHistoryRestore)", () => {
  const frame = (
    props: { seq?: bigint; history?: number; scrolled?: bigint; cols?: number; altScreen?: boolean } = {},
  ) => view(["a", "b"], { seq: 5n, history: 40, scrolled: BigInt(props.history ?? 40), cols: 20, ...props });
  const anchor = {
    runId: 2n,
    cols: 20,
    rows: 2,
    altScreen: false,
    seq: 5n,
    history: 40,
    scrolled: 40,
    position: 7,
    view: null,
  };
  const feed = () => {
    const sent: ClientPayload[] = [];
    const terminal = new TerminalFeed(
      "agent",
      (message) => {
        sent.push(message);
        return true;
      },
      { setTimeout: () => 0, clearTimeout: () => {} },
      () => 1000,
    );
    terminal.setRun(2n);
    return { terminal, sent };
  };

  it("keeps the anchor for the same frame and moves it by the rows that scrolled in", () => {
    expect(anchorShift(anchor, 2n, frame())).toBe(0);
    expect(anchorShift(anchor, 2n, frame({ seq: 9n, history: 43 }))).toBe(3);
    // At a full scrollback the extent stays put while the count moves.
    expect(anchorShift(anchor, 2n, frame({ seq: 9n, history: 40, scrolled: 45n }))).toBe(5);
  });

  it("drops the anchor for another run, size, screen or lost history", () => {
    expect(anchorShift(anchor, 3n, frame())).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ cols: 30 }))).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ altScreen: true }))).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ history: 41 }))).toBeUndefined();
    expect(anchorShift(anchor, 2n, frame({ seq: 9n, history: 10 }))).toBeUndefined();
    // The saved row scrolled out of the daemon's history.
    expect(anchorShift(anchor, 2n, frame({ seq: 9n, history: 40, scrolled: 74n }))).toBeUndefined();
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
