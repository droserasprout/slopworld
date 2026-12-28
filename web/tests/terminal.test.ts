import { create } from "@bufbuild/protobuf";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TerminalFeed } from "../src/hub/terminal";
import {
  acceptsImagePaste,
  choosePasteImage,
  MAX_PASTE_IMAGE_BYTES,
  PasteQueue,
  PasteRefused,
  readClipboard,
  writeClipboard,
} from "../src/platform/clipboard";
import { terminalFontSpec } from "../src/platform/fonts";
import { InputTimingSchema, ScreenViewSchema } from "../src/protocol/gen/slopworld_pb";
import type { ClientPayload } from "../src/protocol/wire";
import { toFrame } from "../src/terminal/frames";
import { TerminalLatency } from "../src/terminal/latency";
import { pathLinkAt, urlAt } from "../src/terminal/links";
import { PendingScroll, TerminalWheel } from "../src/terminal/mouse";
import { TerminalRenderer, wantsEmoji } from "../src/terminal/renderer";
import { Selection } from "../src/terminal/selection";
import { defaultTheme } from "../src/terminal/theme";

// The scrolled count follows the extent unless a test sets it.
const frame = (lines: string[], props: { history?: number; [key: string]: unknown } = {}) =>
  toFrame(
    create(ScreenViewSchema, {
      name: "agent",
      seq: 1n,
      cols: 20,
      rows: lines.length,
      history: 10,
      scrolled: BigInt(props.history ?? 10),
      lines,
      ...props,
    }),
    lines,
  );

describe("selection and links", () => {
  it("includes an entire wide/cluster glyph when hit on its continuation cell", () => {
    const page = frame(["ab界\x1b[5G! \x1b[2;2ze\u0301"]);
    const select = new Selection(page, { row: 0, col: 3 }, "cell");
    select.extend(page, { row: 0, col: 7 });
    expect(select.range(0)).toEqual({ start: 2, end: 8 });
    expect(select.copy()).toBe("界! e\u0301");
  });

  it("takes whole words and lines in history, including backward drags", () => {
    const page = frame(["first word ", "second word "], { off: 10 });
    const word = new Selection(page, { row: 1, col: 8 }, "word");
    expect(word.copy()).toBe("word");
    const line = new Selection(page, { row: 1, col: 8 }, "line");
    line.extend(page, { row: 0, col: 1 });
    expect(line.copy()).toBe("first word\nsecond word");
    line.shift(2);
    expect(line.range(-12)).toEqual({ start: 0, end: page.cols });
  });

  it("leaves clipboard alone when a drag crosses a missing historical row", () => {
    const later = frame(["live"]);
    const earlier = frame(["old"], { off: 3 });
    const select = new Selection(later, { row: 0, col: 2 }, "line");
    select.extend(earlier, { row: 0, col: 0 });
    expect(select.copy()).toBeNull();
  });

  it("recognizes explicit links, strips plain URL punctuation and rejects unsafe schemes", () => {
    const osc = frame(["\x1b]8;;https://example.org/guide\x07界\x1b[3G\x1b]8;;\x07 !"]);
    expect(urlAt(osc, { col: 1, row: 0 })).toMatchObject({ href: "https://example.org/guide" });
    const plain = frame(["(https://example.org/a)."], { cols: 30 });
    expect(urlAt(plain, { col: 12, row: 0 })).toMatchObject({ href: "https://example.org/a" });
    expect(urlAt(plain, { col: 22, row: 0 })).toBeUndefined();
    const sentence = frame(["(see https://example.org/a.)."], { cols: 30 });
    expect(urlAt(sentence, { col: 12, row: 0 })).toMatchObject({ href: "https://example.org/a" });
    const balanced = frame(["https://example.org/a_(b)"], { cols: 30 });
    expect(urlAt(balanced, { col: 12, row: 0 })).toMatchObject({ href: "https://example.org/a_(b)" });
    expect(urlAt(frame(["\x1b]8;;javascript:alert(1)\x07link"]), { col: 0, row: 0 })).toBeUndefined();
  });

  it("joins both sides of a plain URL crossing a full-width row boundary", () => {
    const wrapped = frame(["https://exam", "ple.org/path", ""], { cols: 12 });
    const href = { href: "https://example.org/path" };
    expect(urlAt(wrapped, { col: 5, row: 0 })).toMatchObject(href);
    expect(urlAt(wrapped, { col: 7, row: 1 })).toMatchObject({
      ...href,
      spans: [
        { row: 0, start: 0, end: 12 },
        { row: 1, start: 0, end: 12 },
      ],
    });
  });

  it("recognizes a path with its line number, and the cells of a URL", () => {
    expect(pathLinkAt(frame(["src/main.ts:17:4"]), { col: 4, row: 0 })).toEqual({
      session: "agent",
      path: "src/main.ts",
      line: 17,
    });
    expect(pathLinkAt(frame(["see README.md."]), { col: 6, row: 0 })).toEqual({
      session: "agent",
      path: "README.md",
      line: undefined,
    });
    expect(pathLinkAt(frame(["plain words"]), { col: 2, row: 0 })).toBeUndefined();
    expect(urlAt(frame(["go https://example.org/x now"], { cols: 40 }), { col: 5, row: 0 })?.spans).toEqual([
      { row: 0, start: 3, end: 24 },
    ]);
  });
});

describe("wheel routing", () => {
  const event = (deltaY: number, deltaX = 0, deltaMode = 1) => ({ deltaY, deltaX, deltaMode });

  it("keeps a pinned page in history and routes live application reports by magnitude", () => {
    const wheel = new TerminalWheel();
    const app = { appMouse: true, altScreen: true };
    expect(wheel.route(event(3), app, true, 16, 24)).toEqual({ kind: "history", lines: -3 });
    expect(wheel.route(event(-3), app, false, 16, 24)).toEqual({ kind: "mouse", action: "wheelup", count: 3 });
    expect(wheel.route(event(4, -6), { ...app, appMouse: false }, false, 16, 24)).toEqual({
      kind: "keys",
      key: "Left",
      count: 6,
    });
  });

  it("keeps fractional history travel, bounded per event, and accumulates app reports", () => {
    const wheel = new TerminalWheel();
    const normal = { appMouse: false, altScreen: false };
    expect(wheel.route(event(-6, 0, 0), normal, false, 16, 24)).toEqual({ kind: "history", lines: 0.375 });
    expect(wheel.route(event(-400), normal, false, 16, 24)).toEqual({ kind: "history", lines: 72 });
    const app = { appMouse: true, altScreen: true };
    expect(wheel.route(event(-6, 0, 0), app, false, 16, 24)).toBeUndefined();
    expect(wheel.route(event(-10, 0, 0), app, false, 16, 24)).toEqual({ kind: "mouse", action: "wheelup", count: 1 });
  });

  it("moves history once per frame by the whole wheel travel, without easing", () => {
    const pending = new PendingScroll();
    pending.add(3);
    pending.add(-1);
    expect(pending.take()).toBe(2);
    expect(pending.active).toBe(false);
    pending.add(1);
    pending.stop();
    expect(pending.take()).toBe(0);
  });
});

describe("history feed", () => {
  function setup() {
    const sent: ClientPayload[] = [];
    const feed = new TerminalFeed(
      "agent",
      (message) => {
        sent.push(message);
        return true;
      },
      {
        setTimeout: (callback, ms) => setTimeout(callback, ms),
        clearTimeout: (timer) => clearTimeout(timer as ReturnType<typeof setTimeout>),
      },
      () => 100,
    );
    feed.receive(frame(["live"]));
    const lastScroll = () => {
      const request = sent.at(-1);
      if (request?.case !== "scroll") throw new Error("Expected a scroll request");
      return request.value!;
    };
    return { feed, sent, lastScroll };
  }

  afterEach(() => vi.useRealTimers());

  it("keeps a few captures in flight and defers a resize until returning live", () => {
    vi.useFakeTimers();
    const { feed, sent } = setup();
    const scrolls = () => sent.flatMap((message) => (message?.case === "scroll" ? [message.value!] : []));
    const at = (off: number) => scrolls().find((request) => request.off === off)!;
    feed.scrollBy(2);
    // The hole under the view, then lookahead, up to the in-flight limit.
    expect(scrolls().map((request) => request.off)).toEqual([2, 3, 4]);
    feed.scrollBy(1);
    feed.resize({ cols: 30, rows: 12 });
    // Row 3 is already asked for, and the resize waits for live.
    expect(sent).toHaveLength(3);
    feed.receive(frame(["obsolete"], { off: 2, requestId: at(2).requestId }));
    expect(feed.history.get()).toBeNull();
    feed.receive(frame(["history"], { off: 3, requestId: at(3).requestId }));
    expect(feed.history.get()?.lines).toEqual(["history"]);
    feed.receive(frame(["more"], { seq: 2n, history: 11 }));
    expect(feed.history.get()?.off).toBe(4);
    feed.followLive();
    expect(sent.at(-1)).toMatchObject({ case: "resize", value: { cols: 30, rows: 12 } });
  });

  it("drops pre-reconnect and pre-run history replies even when offsets match", () => {
    vi.useFakeTimers();
    const { feed, lastScroll } = setup();
    feed.setRun(1n);
    feed.scrollBy(3);
    const first = lastScroll();
    feed.connectionReset();
    expect(feed.mouse("press", 1, 0)).toBe(false);
    feed.receive(frame(["new connection"]));
    feed.scrollBy(3);
    const second = lastScroll();
    feed.receive(frame(["stale"], { off: 3, requestId: first.requestId }));
    expect(feed.history.get()).toBeNull();
    feed.setRun(2n);
    feed.receive(frame(["running"], { seq: 2n }));
    feed.receive(frame(["old run"], { off: 3, requestId: second.requestId }));
    expect(feed.history.get()).toBeNull();
    expect(feed.live.get()?.lines).toEqual(["running"]);
  });

  it("reissues the newer target after a timeout and handles a live fallback", () => {
    vi.useFakeTimers();
    const { feed, lastScroll } = setup();
    feed.scrollBy(3);
    const first = lastScroll();
    feed.followLive();
    feed.scrollBy(3);
    vi.advanceTimersByTime(1500);
    const second = lastScroll();
    expect(second.requestId).not.toBe(first.requestId);
    feed.receive(frame(["live"], { requestId: second.requestId, history: 0 }));
    expect(feed.historyOff).toBe(0);
    expect(feed.history.get()).toBeNull();
  });

  it("shows a reply that comes after its request was repeated", () => {
    vi.useFakeTimers();
    const { feed, sent, lastScroll } = setup();
    const scrolls = () => sent.filter((message) => message?.case === "scroll").length;
    feed.scrollBy(3);
    const first = sent.find((message) => message?.case === "scroll")!.value as { off: number; requestId: bigint };
    const before = scrolls();
    vi.advanceTimersByTime(3000);
    // The daemon still holds the late ones: a slow link gets probes, not another full round.
    expect(scrolls() - before).toBeLessThanOrEqual(2);
    feed.receive(frame(["late"], { off: first.off, requestId: first.requestId }));
    expect(feed.history.get()?.lines).toEqual(["late"]);
    expect(lastScroll().requestId).toBeGreaterThan(first.requestId);
  });

  it("shows a reply that comes after its slot was given up", () => {
    vi.useFakeTimers();
    const { feed, sent } = setup();
    feed.scrollBy(3);
    const first = sent.find((message) => message?.case === "scroll")!.value as { off: number; requestId: bigint };
    vi.advanceTimersByTime(11_000);
    feed.receive(frame(["very late"], { off: first.off, requestId: first.requestId }));
    expect(feed.history.get()?.lines).toEqual(["very late"]);
  });

  it("asks again for a capture the daemon skipped once a later one is answered", () => {
    vi.useFakeTimers();
    const { feed, sent } = setup();
    const scrolls = () => sent.flatMap((message) => (message?.case === "scroll" ? [message.value!] : []));
    feed.scrollBy(2);
    const [skipped, answered] = scrolls();
    feed.receive(frame(["later"], { off: answered!.off, requestId: answered!.requestId }));
    expect(feed.history.get()).toBeNull();
    expect(scrolls().filter(({ off }) => off === skipped!.off)).toHaveLength(2);
  });

  it("sends its size again after input when another client sized the session", () => {
    const { feed, sent } = setup();
    feed.resize({ cols: 30, rows: 12 });
    // The daemon ignored that resize: another client owned the size.
    feed.receive(frame(["live"], { seq: 2n }));
    feed.keys(["a"], true);
    feed.receive(frame(["live"], { seq: 3n, cols: 30, rows: 12 }));
    feed.keys(["b"], true);
    feed.paste("c");
    const cases = sent.map((message) => message?.case).filter((kind) => kind !== "scroll");
    expect(cases).toEqual(["resize", "keys", "resize", "keys", "paste"]);
    expect(sent[2]).toMatchObject({ case: "resize", value: { cols: 30, rows: 12 } });
  });

  it("forwards run-tagged input, daemon-side paste and complete mouse reports", () => {
    const { feed, sent } = setup();
    feed.setRun(7n);
    feed.keys(["S-Enter"], false);
    feed.paste("literal\ntext");
    feed.mouse("wheeldown", 6, 3, 0, 2);
    expect(sent).toMatchObject([
      { case: "keys", value: { keys: ["S-Enter"], runId: 7n } },
      { case: "paste", value: { text: "literal\ntext", runId: 7n } },
      { case: "mouse", value: { action: "wheeldown", col: 6, row: 3, count: 2 } },
    ]);
  });
});

describe("clipboard", () => {
  it("keeps browser PRIMARY available through a separate text store", async () => {
    await writeClipboard("browser", "primary", "selected");
    expect(await readClipboard("browser", "primary")).toBe("selected");
  });

  it("orders input behind a pending paste and drops stale or failed reads", async () => {
    const queue = new PasteQueue();
    const log: string[] = [];
    const push = (text: string) => log.push(text);
    let release!: (text: string) => void;
    queue.submit(
      new Promise<string>((resolve) => {
        release = resolve;
      }),
      () => true,
      push,
      () => push("error"),
    );
    queue.perform(() => push("keypress"));
    queue.submit(
      Promise.resolve("old run"),
      () => false,
      push,
      () => push("error"),
    );
    queue.submit(
      Promise.reject(new Error()),
      () => true,
      push,
      () => push("error"),
    );
    release("clipboard");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(log).toEqual(["clipboard", "keypress", "error"]);
  });

  it("reports keystrokes a reset discarded behind a pending paste", async () => {
    const queue = new PasteQueue();
    const log: string[] = [];
    let release!: (text: string) => void;
    queue.submit(
      new Promise<string>((resolve) => {
        release = resolve;
      }),
      () => true,
      () => undefined,
      () => undefined,
    );
    queue.perform(
      () => log.push("sent"),
      () => log.push("dropped"),
    );
    queue.reset();
    release("late");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(log).toEqual(["dropped"]);
  });
});

describe("renderer and latency", () => {
  function mockRenderer() {
    const ctx = {
      fillRect: vi.fn(),
      fillText: vi.fn(),
      measureText: vi.fn(() => ({ width: 8 })),
      drawImage: vi.fn(),
      setTransform: vi.fn(),
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      rect: vi.fn(),
      clip: vi.fn(),
    };
    const surfaces: HTMLCanvasElement[] = [];
    const canvas = () => {
      const surface = { getContext: () => ctx, style: {}, width: 0, height: 0 } as unknown as HTMLCanvasElement;
      surfaces.push(surface);
      return surface;
    };
    const renderer = new TerminalRenderer(canvas(), defaultTheme, { family: "monospace", size: 14 }, canvas);
    return { ctx, renderer, surfaces };
  }

  it("repaints only changed text or cursor rows", () => {
    const { ctx, renderer } = mockRenderer();
    renderer.paint(frame(["top", "bottom"]), true);
    ctx.fillRect.mockClear();
    renderer.paint(frame(["top", "bottom"]), true);
    expect(ctx.fillRect).not.toHaveBeenCalled();
    renderer.paint(frame(["top", "edited"]), true);
    expect(ctx.fillRect).toHaveBeenCalledTimes(1);
  });

  it("moves rows a live frame scrolled instead of painting their glyphs again", () => {
    const { ctx, renderer } = mockRenderer();
    const live = (seq: bigint, scrolled: number, lines: string[]) =>
      frame(lines, { seq, history: scrolled, cx: 0, cy: lines.length - 1 });
    renderer.paint(live(1n, 10, ["one", "two", "three", "four"]), true);
    ctx.fillText.mockClear();
    renderer.paint(live(2n, 11, ["two", "three", "four", "five"]), true);
    const painted = ctx.fillText.mock.calls.map((call) => call[0]).join("");
    expect(painted.startsWith("fourfive")).toBe(true);
    expect(painted).not.toMatch(/two|three/);
    expect(ctx.drawImage).toHaveBeenCalled();
  });

  it("leaves a history view pinned under scrolling output as painted", () => {
    const { ctx, renderer } = mockRenderer();
    const lines = Array.from({ length: 40 }, (_, row) => `history line ${row}`);
    const pinned = frame(lines, { off: 5 });
    renderer.paint(pinned, false);
    ctx.fillText.mockClear();
    ctx.drawImage.mockClear();
    // The feed republishes the same rows one line further from live.
    renderer.paint({ ...pinned, off: 6 }, false);
    expect(ctx.fillText).not.toHaveBeenCalled();
    expect(ctx.drawImage).not.toHaveBeenCalled();
    // A user scroll brings new rows: the rest still move rather than repaint.
    renderer.paint(frame(lines.slice(1).concat("history line 40"), { off: 5 }), false);
    // The mock measures every string as one cell, so text draws glyph by glyph
    // and blanks draw nothing: compare the glyphs joined without spaces.
    const painted = ctx.fillText.mock.calls.map((call) => call[0]).join("");
    expect(painted).toContain("historyline40");
    expect(painted).not.toContain("historyline20");
  });

  it("frees its surfaces on release and repaints everything on the next paint", () => {
    const { ctx, renderer, surfaces } = mockRenderer();
    const shown = frame(["top", "bottom"]);
    renderer.paint(shown, true);
    // The screen and its layer.
    expect(surfaces.slice(0, 2).map((surface) => surface.width * surface.height)).not.toContain(0);
    renderer.release();
    expect(surfaces.slice(0, 2).map((surface) => surface.width + surface.height)).toEqual([0, 0]);
    ctx.fillText.mockClear();
    renderer.paint(shown, true);
    // Glyph by glyph under the mock (see above).
    const painted = ctx.fillText.mock.calls.map((call) => call[0]).join("");
    expect(painted).toContain("top");
    expect(painted).toContain("bottom");
  });

  it("draws a plain ASCII run in one call only when the font keeps it on the grid", () => {
    const grid = (advance: number) => {
      const ctx = {
        fillRect: vi.fn(),
        fillText: vi.fn(),
        drawImage: vi.fn(),
        textRendering: "auto",
        font: "",
        // CJK advances two cells: it never joins a one-cell batch.
        measureText: vi.fn((text: string) => ({
          width: [...text].reduce((sum, ch) => sum + (ch > "\u3000" ? 2 : 1), 0) * advance,
        })),
        setTransform: vi.fn(),
        save: vi.fn(),
        restore: vi.fn(),
        beginPath: vi.fn(),
        rect: vi.fn(),
        clip: vi.fn(),
        translate: vi.fn(),
        scale: vi.fn(),
      };
      const canvas = () => ({ getContext: () => ctx, style: {}, width: 0, height: 0 }) as unknown as HTMLCanvasElement;
      new TerminalRenderer(canvas(), defaultTheme, { family: "monospace", size: 14 }, canvas).paint(
        frame(["ab->cd", "日本"]),
        false,
      );
      return ctx.fillText.mock.calls.map((call) => call[0]);
    };
    // Monospace: the ASCII row is one call; the wide glyphs stay one call each.
    expect(grid(8)).toEqual(["ab->cd", "日", "本"]);
  });

  it("draws one-cell symbols beside ASCII in one call and fits wider ones alone", () => {
    const ctx = {
      fillRect: vi.fn(),
      fillText: vi.fn(),
      drawImage: vi.fn(),
      textRendering: "auto",
      font: "",
      measureText: vi.fn((text: string) => ({ width: [...text].reduce((sum, ch) => sum + (ch === "⏺" ? 12 : 8), 0) })),
      setTransform: vi.fn(),
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      rect: vi.fn(),
      clip: vi.fn(),
      translate: vi.fn(),
      scale: vi.fn(),
    };
    const canvas = () => ({ getContext: () => ctx, style: {}, width: 0, height: 0 }) as unknown as HTMLCanvasElement;
    new TerminalRenderer(canvas(), defaultTheme, { family: "monospace", size: 14 }, canvas).paint(
      frame(["│ ab │⏺ ok"]),
      false,
    );
    expect(ctx.fillText.mock.calls.map((call) => call[0])).toEqual(["│ ab │", "⏺", " ok"]);
  });

  it("without textRendering, draws a run in one call only when the font joins no glyphs", () => {
    const calls = (joins: boolean) => {
      let whole = true;
      const ctx = {
        fillRect: vi.fn(),
        drawImage: vi.fn(),
        font: "",
        fillStyle: "",
        measureText: vi.fn((text: string) => ({ width: text.length * 8 })),
        fillText: vi.fn((text: string) => {
          whole = text.length > 1;
        }),
        getImageData: vi.fn((_x: number, _y: number, width: number, height: number) => ({
          data: new Uint8ClampedArray(width * height * 4).fill(joins && whole ? 255 : 0),
        })),
        setTransform: vi.fn(),
        save: vi.fn(),
        restore: vi.fn(),
        beginPath: vi.fn(),
        rect: vi.fn(),
        clip: vi.fn(),
      };
      const canvas = () => ({ getContext: () => ctx, style: {}, width: 0, height: 0 }) as unknown as HTMLCanvasElement;
      const renderer = new TerminalRenderer(canvas(), defaultTheme, { family: "monospace", size: 14 }, canvas);
      ctx.fillText.mockClear();
      renderer.paint(frame(["ab->cd"]), false);
      return ctx.fillText.mock.calls.map((call) => call[0]);
    };
    expect(calls(false)).toContain("ab->cd");
    const joined = calls(true);
    expect(joined).not.toContain("ab->cd");
    expect(joined.slice(-6)).toEqual(["a", "b", "-", ">", "c", "d"]);
  });

  it("with ligatures on, draws a joining font's run in one call and asks the context for them", () => {
    const paint = (textRendering: boolean) => {
      const ctx: Record<string, unknown> = {
        fillRect: vi.fn(),
        drawImage: vi.fn(),
        font: "",
        fillStyle: "",
        measureText: vi.fn((text: string) => ({ width: text.length * 8 })),
        fillText: vi.fn(),
        // Every probe differs: the font joins glyphs.
        getImageData: vi.fn(() => ({ data: new Uint8ClampedArray([Math.random() * 255]) })),
        setTransform: vi.fn(),
        save: vi.fn(),
        restore: vi.fn(),
        beginPath: vi.fn(),
        rect: vi.fn(),
        clip: vi.fn(),
      };
      if (textRendering) ctx.textRendering = "auto";
      const canvas = () => ({ getContext: () => ctx, style: {}, width: 0, height: 0 }) as unknown as HTMLCanvasElement;
      const font = { family: "monospace", size: 14, ligatures: true };
      new TerminalRenderer(canvas(), defaultTheme, font, canvas).paint(frame(["ab->cd"]), false);
      return { drawn: (ctx.fillText as ReturnType<typeof vi.fn>).mock.calls.map((call) => call[0]), ctx };
    };
    const withSetting = paint(true);
    expect(withSetting.drawn).toContain("ab->cd");
    expect(withSetting.ctx.textRendering).toBe("optimizeLegibility");
    expect(paint(false).drawn).toContain("ab->cd");
  });

  it("draws emoji presentation with the color faces first and keeps a joined sequence whole", () => {
    const ctx = {
      fillRect: vi.fn(),
      drawImage: vi.fn(),
      textRendering: "auto",
      font: "",
      measureText: vi.fn(() => ({ width: 8 })),
      setTransform: vi.fn(),
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      rect: vi.fn(),
      clip: vi.fn(),
      fillText: vi.fn(),
    };
    const drawn: [string, string][] = [];
    ctx.fillText.mockImplementation((text: string) => drawn.push([text, ctx.font]));
    const canvas = () => ({ getContext: () => ctx, style: {}, width: 0, height: 0 }) as unknown as HTMLCanvasElement;
    const font = { family: '"Mono", monospace', emoji: '"Noto Color Emoji", "Mono", monospace', size: 14 };
    // A wide default-emoji base, a ZWJ cluster from the daemon, then a text-default arrow.
    new TerminalRenderer(canvas(), defaultTheme, font, canvas).paint(
      frame(["😐\x1b[3G\x1b[4;2z😶\u200d🌫\ufe0f\x1b[5G↔"]),
      false,
    );
    expect(drawn).toEqual([
      ["😐", '14px "Noto Color Emoji", "Mono", monospace'],
      ["😶\u200d🌫\ufe0f", '14px "Noto Color Emoji", "Mono", monospace'],
      ["↔", '14px "Mono", monospace'],
    ]);
  });

  it("asks for emoji presentation only where Unicode does", () => {
    for (const glyph of [
      "😐",
      "😶\u200d🌫\ufe0f",
      "🙂\u200d↔",
      "☺\ufe0f",
      "1\ufe0f\u20e3",
      "👍🏽",
      "🇫🇷",
      "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
    ]) {
      expect(wantsEmoji(glyph), glyph).toBe(true);
    }
    for (const glyph of ["↔", "☺", "😐\ufe0e", "©", "a", "界"]) expect(wantsEmoji(glyph), glyph).toBe(false);
  });

  it("scrolls history by moving painted rows, and between lines without painting", () => {
    const { ctx, renderer } = mockRenderer();
    const lines = ["a", "b", "c", "d"];
    const view = (rows: string[], off: number, shift = 0, below?: string) => ({
      ...frame(rows, { off }),
      shift,
      below,
    });
    renderer.paint(view(lines, 2), false);
    ctx.fillText.mockClear();
    // Half a line further: the same rows, composited lower.
    renderer.paint(view(lines, 2, 0.5, "e"), false);
    expect(ctx.fillText).toHaveBeenCalledTimes(1);
    expect(ctx.fillText).toHaveBeenCalledWith("e", expect.any(Number), expect.any(Number));
    ctx.fillText.mockClear();
    // One whole line up: three rows move, only the new top row is painted.
    renderer.paint(view(["z", "a", "b", "c"], 3, 0.5, "d"), false);
    expect(ctx.fillText.mock.calls.map((call) => call[0])).toEqual(["z"]);
  });

  describe("device pixel rows", () => {
    afterEach(() => vi.unstubAllGlobals());

    it("keeps rows whole device pixels at a fractional scale, so a one-row scroll paints one row", () => {
      // 14px at line height 1.25 is an 18px cell: 22.5 device pixels at 125%.
      vi.stubGlobal("devicePixelRatio", 1.25);
      const { ctx, renderer, surfaces } = mockRenderer();
      renderer.setFont({ family: "monospace", size: 14, lineHeight: 1.25 });
      expect(renderer.metrics.height * 1.25).toBe(23);
      const live = (scrolled: number) =>
        frame(
          Array.from({ length: 50 }, (_, row) => `line ${row + scrolled}`),
          { seq: BigInt(scrolled), history: scrolled, cx: 0, cy: 49 },
        );
      renderer.paint(live(0), true);
      expect(surfaces[0]!.height).toBe(50 * 23);
      ctx.fillText.mockClear();
      ctx.drawImage.mockClear();
      renderer.paint(live(1), true);
      // The new row, the row the cursor left, and the cursor's glyph (glyph by glyph
      // under the mock): no other row is painted again.
      expect(ctx.fillText.mock.calls.map((call) => call[0]).join("")).toBe("line49line50l");
      // The ring rotated: the only copy is the composite.
      expect(ctx.drawImage).toHaveBeenCalledTimes(1);
    });

    it("paints each slot once when the grid shrinks below the cursor's old row", () => {
      vi.stubGlobal("devicePixelRatio", 1);
      const { ctx, renderer } = mockRenderer();
      const pitch = renderer.metrics.height;
      const lines = (rows: number) => Array.from({ length: rows }, (_, row) => `line ${row}`);
      renderer.paint(frame(lines(50), { cx: 0, cy: 49 }), true);
      ctx.setTransform.mockClear();
      renderer.paint(frame(lines(40), { cx: 0, cy: 39 }), true);
      // Row 49 of the old grid would wrap onto slot 8 of the new 41-slot ring.
      const slots = ctx.setTransform.mock.calls.filter((call) => call[0] === 1 && call[5] === 8 * pitch);
      expect(slots).toHaveLength(1);
    });

    it("composites only the bands of rows it painted", () => {
      vi.stubGlobal("devicePixelRatio", 1);
      const { ctx, renderer, surfaces } = mockRenderer();
      const pitch = renderer.metrics.height;
      renderer.paint(frame(["a", "b", "c", "d"]), false);
      const width = surfaces[0]!.width;
      ctx.drawImage.mockClear();
      renderer.paint(frame(["a", "b", "C", "d"]), false);
      expect(ctx.drawImage.mock.calls).toEqual([[surfaces[1], 0, 2 * pitch, width, pitch, 0, 2 * pitch, width, pitch]]);
    });

    it("paints and composites rows from their ring slots after a scroll", () => {
      vi.stubGlobal("devicePixelRatio", 1);
      const { ctx, renderer, surfaces } = mockRenderer();
      const pitch = renderer.metrics.height;
      const live = (scrolled: number, lines: string[]) => frame(lines, { seq: BigInt(scrolled), history: scrolled });
      renderer.paint(live(10, ["a", "b", "c", "d"]), false);
      renderer.paint(live(11, ["b", "c", "d", "e"]), false);
      const width = surfaces[0]!.width;
      ctx.drawImage.mockClear();
      ctx.setTransform.mockClear();
      // Screen row 3 now lives in slot 4 (five slots, origin 1).
      renderer.paint(live(11, ["b", "c", "d", "E"]), false);
      expect(ctx.setTransform).toHaveBeenCalledWith(1, 0, 0, 1, 0, 4 * pitch);
      expect(ctx.drawImage.mock.calls).toEqual([[surfaces[1], 0, 4 * pitch, width, pitch, 0, 3 * pitch, width, pitch]]);
      ctx.drawImage.mockClear();
      // Scrolled into history by half a row: the band wraps past the last slot.
      renderer.paint({ ...live(11, ["b", "c", "d", "E"]), off: 0, shift: 0.5, below: "" }, false);
      const lift = Math.round(pitch / 2);
      expect(ctx.drawImage.mock.calls).toEqual([
        [surfaces[1], 0, pitch + lift, width, 4 * pitch - lift, 0, 0, width, 4 * pitch - lift],
        [surfaces[1], 0, 0, width, lift, 0, 4 * pitch - lift, width, lift],
      ]);
    });
  });

  it("joins a coalesced paint and reports client and daemon timings in their own clock domains", () => {
    const latency = new TerminalLatency();
    latency.enabled = true;
    const id = latency.start("agent", 200)!;
    expect(id).toMatch(/^[0-9a-f]{32}$/);
    latency.receive(
      frame(["a"], {
        seq: 2n,
        inputTimings: [
          create(InputTimingSchema, {
            id,
            receivedUs: 300_000n,
            tmuxUs: 301_000n,
            tmuxDoneUs: 304_000n,
            sendUs: 307_000n,
          }),
        ],
      }),
    );
    latency.paint(frame(["ab"], { seq: 3n }), 218);
    expect(latency.report(218)).toMatchObject({
      samples: 1,
      clientMs: { p95: 18 },
      daemonMs: { p95: 7 },
      tmuxMs: { p95: 3 },
    });
    latency.start("agent", 219);
    latency.reset("agent");
    expect(latency.report(219)).toMatchObject({ pending: 0, expired: 1 });
  });

  it("quotes and deduplicates selected and fallback font names", () => {
    const font = terminalFontSpec(16, ['Space "Mono"', "Noto Sans Mono", "Noto Sans Mono"]);
    expect(font.family).toContain('"Space \\22 Mono\\22 "');
    expect(font.family.match(/"Noto Sans Mono"/g)).toHaveLength(1);
  });

  it("puts color emoji faces before the terminal font for emoji presentation", () => {
    const font = terminalFontSpec(14, ["Mono", "DejaVu Sans", "Twemoji"]);
    expect(font.emoji).toBe(`"Twemoji", "Noto Color Emoji", ${font.family}`);
  });
});

describe("image paste admission", () => {
  const agent = (commandPreset: string, host = false) => ({ host, launch: { commandPreset } });
  it("follows the command preset, not the resolved command line", () => {
    expect(acceptsImagePaste(agent("claude"))).toBe(true);
    expect(acceptsImagePaste(agent("codex"))).toBe(true);
    const launch = { commandPreset: "claude", agent: "/usr/bin/claude --flag" };
    expect(acceptsImagePaste({ host: false, launch })).toBe(true);
    expect(acceptsImagePaste(agent("aider"))).toBe(false);
  });
  it("never sends an image to a host shell or an unknown session", () => {
    expect(acceptsImagePaste(agent("claude", true))).toBe(false);
    expect(acceptsImagePaste(undefined)).toBe(false);
  });
});

describe("clipboard image choice", () => {
  const file = (type: string, size = 10) => ({ type, size });
  it("takes any image type the daemon imports, preferring PNG", () => {
    expect(choosePasteImage([file("image/jpeg")])).toEqual(file("image/jpeg"));
    expect(choosePasteImage([file("image/webp"), file("image/png")])).toEqual(file("image/png"));
    expect(choosePasteImage([file("image/gif")])).toEqual(file("image/gif"));
  });
  it("ignores clipboards without an image", () => {
    expect(choosePasteImage([])).toBeUndefined();
    expect(choosePasteImage([file("application/pdf")])).toBeUndefined();
  });
  it("explains an image it cannot send", () => {
    expect(choosePasteImage([file("image/bmp")])).toBeInstanceOf(PasteRefused);
    const big = choosePasteImage([file("image/jpeg", MAX_PASTE_IMAGE_BYTES + 1)]);
    expect(big instanceof PasteRefused && big.message).toBe("Clipboard image exceeds 20 MiB");
  });
});
