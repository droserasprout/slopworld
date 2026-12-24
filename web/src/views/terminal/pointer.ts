//! Pointer ownership for one terminal pane. Local selection retains mouse
//! capture and forwarded presses always pair with a release or a stream reset.
//! A touch drags the view like a wheel instead of selecting; a tap focuses and clicks.
//! Holding a finger still raises a bubble that offers selection or the pane menu; in
//! selection, a drag extends the selection instead of scrolling.

import type { BufferRows, TerminalFeed } from "../../hub/terminal";
import type { ClipboardHost, ClipboardSelection } from "../../platform/clipboard";
import { type Frame, shownLine, shownRowCount } from "../../terminal/frames";
import { cardKeyAt, type LinkSpan, pathLinkAt, type TerminalPathRequest, urlAt } from "../../terminal/links";
import { shownRowAt, type TerminalRenderer } from "../../terminal/renderer";
import { type Cell, contentColumns, Selection } from "../../terminal/selection";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";

interface Pane {
  host(): HTMLDivElement;
  canvas(): HTMLCanvasElement;
  renderer(): TerminalRenderer | null;
  feed(): TerminalFeed | null;
  shown(): Frame | null;
  schedule(): void;
  focus(): void;
  /** Scroll as a wheel would by `deltaY` pixels (positive moves toward live output). */
  swipe(position: Position, deltaY: number): void;
  sendText(): void;
  paste(selection: ClipboardSelection): void;
  copy(text: string, selection: ClipboardSelection): void;
  openUrl(href: string): void;
  openPath(request: TerminalPathRequest, x: number, y: number): void;
  /** Whether a word shaped like a card key may name a card. */
  mayNameCard(key: string): boolean;
  /** Hover text for a card held in memory; undefined for any other key. */
  cardTip(key: string): string | undefined;
  openCard(key: string): void;
  /** Hover moved onto, along or off a URL or a known card's key. */
  hover(link: HoveredLink | null): void;
  menu(parts: MenuParts): readonly MenuItem[];
  /** Show the touch bubble at a client position, or hide it. */
  bubble(bubble: TouchBubble | null): void;
  readonly platform: ClipboardHost;
}

/** What the pointer knows when the menu opens; the pane adds the session actions. */
interface MenuParts {
  readonly url?: string;
  readonly selection: string | null;
  readonly current: (run: () => void) => () => void;
  copySelection(): void;
  selectAll(): void;
}

/** A link under the pointer: its hover text and the cells it covers. */
export interface HoveredLink {
  readonly tip: string;
  readonly spans: readonly LinkSpan[];
}

interface Position {
  readonly clientX: number;
  readonly clientY: number;
}

interface Gesture {
  readonly id: number;
  readonly frame: Frame;
  readonly start: Cell;
  cell: Cell;
  last: Position;
  forwarded: boolean;
}

/** Finger travel before a touch counts as a swipe rather than a tap. */
const TOUCH_SLOP = 8;
/** How long a still finger waits before the bubble appears. */
const TOUCH_HOLD_MS = 450;
/** The browser's own long-press menu can follow a lifted finger by this much. */
const TOUCH_MENU_GRACE_MS = 1000;

/** The touch bubble: `hold` offers Select and Menu, `selected` offers Copy and Menu. */
export interface TouchBubble {
  readonly clientX: number;
  readonly clientY: number;
  readonly kind: "hold" | "selected";
}

interface Touch {
  readonly id: number;
  readonly startX: number;
  readonly startY: number;
  lastY: number;
  /** Moved past the slop: scrolling, or extending the selection. */
  moved: boolean;
  /** The bubble came up while this finger was down. */
  held: boolean;
  timer: number;
}

export class TerminalPointer {
  #selection: Selection | null = null;
  #gesture: Gesture | null = null;
  #touch: Touch | null = null;
  /** Touch drags extend the selection until a tap ends selection. */
  #touchSelecting = false;
  #touchEnded = -Infinity;
  #bubble: TouchBubble | null = null;
  #click: { time: number; cell: Cell; count: number } | null = null;
  #edgeTimer = 0;
  /** Cancels the history rows Select all is waiting for. */
  #stopCollect: (() => void) | null = null;
  /** Copy asked for while Select all waited: copy when the rows arrive. */
  #copyWhenCollected = false;
  /**
   * Select all's fallback to the page where it began, taken when the feed had no frame
   * (new run, reconnect). The next live frame is a different screen, so it drops this.
   */
  #pageFallback: Selection | null = null;

  constructor(private readonly pane: Pane) {}

  cellAt(position: Position, frame: Frame): Cell {
    const box = this.pane.canvas().getBoundingClientRect();
    const renderer = this.pane.renderer();
    if (!renderer) return { col: 0, row: 0 };
    const { metrics, dpr } = renderer;
    const col = Math.floor((position.clientX - box.left) / metrics.width);
    // The rows where they are drawn: a history view between lines is lifted by whole device pixels.
    const row = shownRowAt(position.clientY - box.top, frame.shift ?? 0, metrics.height, dpr);
    return {
      col: Math.max(0, Math.min(frame.cols - 1, col)),
      row: Math.max(0, Math.min(shownRowCount(frame) - 1, row)),
    };
  }

  range(row: number) {
    return this.#selection?.range(row);
  }

  clear(): void {
    this.#stopCollecting();
    this.#touchSelecting = false;
    if (this.#bubble?.kind === "selected") this.#showBubble(null);
    if (!this.#selection) return;
    this.#selection = null;
    this.pane.schedule();
  }

  /** Copy the selection; true when it is copied or will be once Select all has its rows. */
  copy(): boolean {
    if (this.#stopCollect) {
      this.#copyWhenCollected = true;
      return true;
    }
    const text = this.#selection?.copy();
    if (text == null) return false;
    this.pane.copy(text, "clipboard");
    return true;
  }

  #publishPrimary(): void {
    const text = this.#selection?.copy();
    if (!text) return;
    this.pane.copy(text, "primary");
  }

  down(event: PointerEvent): void {
    if (event.target instanceof HTMLButtonElement || this.#gesture || this.#touch) return;
    if (event.pointerType === "touch") {
      // Focus waits for the tap: focusing on every swipe would raise the soft keyboard.
      if (event.button !== 0) return;
      // Cancelling the press stops the emulated mouse events, whose mousedown would blur the input.
      event.preventDefault();
      if (this.#bubble?.kind === "hold") this.#showBubble(null);
      const touch: Touch = {
        id: event.pointerId,
        startX: event.clientX,
        startY: event.clientY,
        lastY: event.clientY,
        moved: false,
        held: false,
        timer: 0,
      };
      if (!this.#touchSelecting) {
        touch.timer = window.setTimeout(() => {
          if (this.#touch !== touch || touch.moved) return;
          touch.held = true;
          navigator.vibrate?.(10);
          this.#showBubble({ clientX: touch.startX, clientY: touch.startY, kind: "hold" });
        }, TOUCH_HOLD_MS);
      }
      this.#touch = touch;
      this.pane.host().setPointerCapture(event.pointerId);
      return;
    }
    this.#showBubble(null);
    if (event.button !== 2) event.preventDefault();
    this.pane.focus();
    const frame = this.pane.shown();
    const feed = this.pane.feed();
    if (!feed) return;
    if (event.button === 1) {
      this.#click = null;
      this.pane.paste("primary");
      return;
    }
    if (event.button !== 0 || !frame) return;
    this.pane.sendText();
    const cell = this.cellAt(event, frame);
    // Ctrl+click opens a URL, else a file path's menu, else a card, before any
    // application sees the click: a TUI might consume it.
    if (event.ctrlKey) {
      const url = urlAt(frame, cell);
      const path = url ? undefined : pathLinkAt(frame, cell);
      const card = url || path ? undefined : cardKeyAt(frame, cell);
      if (url || path || (card && this.pane.mayNameCard(card.key))) {
        this.#click = null;
        if (url) this.pane.openUrl(url.href);
        else if (path) this.pane.openPath(path, event.clientX, event.clientY);
        else this.pane.openCard(card!.key);
        return;
      }
    }
    this.clear();
    const forwarded = !event.shiftKey && !feed.historyOff && frame.appMouse && feed.mouse("press", cell.col, cell.row);
    if (forwarded) {
      this.#click = null;
    } else {
      const click = this.#click;
      const nearby = click && Math.abs(cell.col - click.cell.col) <= 1 && cell.row === click.cell.row;
      const count = nearby && event.timeStamp - click.time <= 450 ? (click.count % 3) + 1 : 1;
      this.#click = { cell, time: event.timeStamp, count };
      // A double-click past the row's text selects nothing.
      const blank = count === 2 && cell.col >= contentColumns(shownLine(frame, cell.row) ?? "", frame.cols);
      this.#selection = new Selection(frame, cell, count === 1 || blank ? "cell" : count === 2 ? "word" : "line");
      this.pane.schedule();
    }
    this.#gesture = { id: event.pointerId, frame, start: cell, cell, last: event, forwarded };
    this.pane.host().setPointerCapture(event.pointerId);
  }

  move(event: PointerEvent): void {
    const touch = this.#touch;
    if (touch) {
      if (event.pointerId !== touch.id || touch.held) return;
      if (!touch.moved && Math.hypot(event.clientX - touch.startX, event.clientY - touch.startY) < TOUCH_SLOP) return;
      touch.moved = true;
      window.clearTimeout(touch.timer);
      if (this.#touchSelecting) {
        const frame = this.pane.shown();
        if (frame) this.#selection?.extend(frame, this.cellAt(event, frame));
        if (this.#bubble) this.#showBubble(null);
        this.pane.schedule();
        return;
      }
      // The content follows the finger: dragging up reveals newer rows, as wheeling down does.
      const deltaY = touch.lastY - event.clientY;
      touch.lastY = event.clientY;
      if (deltaY) this.pane.swipe(event, deltaY);
      return;
    }
    const gesture = this.#gesture;
    const frame = this.pane.shown();
    if (!gesture) this.#trackHover(event, frame);
    if (!gesture || event.pointerId !== gesture.id || !frame) return;
    gesture.last = event;
    const cell = this.cellAt(event, frame);
    if (gesture.forwarded) {
      if (cell.col === gesture.cell.col && cell.row === gesture.cell.row) return;
      if (this.pane.feed()?.live.get()?.appDrag) {
        this.pane.feed()?.mouse("drag", cell.col, cell.row);
        gesture.cell = cell;
        return;
      }
      this.pane.feed()?.mouse("release", gesture.cell.col, gesture.cell.row);
      gesture.forwarded = false;
      this.#selection = new Selection(gesture.frame, gesture.start, "cell");
    }
    if (cell.col !== gesture.start.col || cell.row !== gesture.start.row) this.#click = null;
    gesture.cell = cell;
    this.#selection?.extend(frame, cell);
    this.#updateEdgeScroll();
    this.pane.schedule();
  }

  up(event: PointerEvent): void {
    const touch = this.#touch;
    if (touch?.id === event.pointerId) {
      this.cancel();
      this.#touchEnded = event.timeStamp;
      if (touch.held) return;
      if (this.#touchSelecting && touch.moved) {
        this.#publishPrimary();
        this.#showBubble({ clientX: event.clientX, clientY: event.clientY, kind: "selected" });
      } else if (!touch.moved) {
        this.#tap(event);
      }
      return;
    }
    if (this.#gesture?.id !== event.pointerId || event.button !== 0) return;
    const frame = this.pane.shown();
    if (frame) {
      const cell = this.cellAt(event, frame);
      if (this.#gesture.forwarded) this.#gesture.cell = cell;
      else this.#selection?.extend(frame, cell);
    }
    const local = !this.#gesture.forwarded;
    this.cancel();
    if (local) this.#publishPrimary();
    this.pane.schedule();
  }

  /** A touch that did not travel: focus, and click a TUI that reads the mouse. */
  #tap(event: PointerEvent): void {
    this.pane.focus();
    this.pane.sendText();
    this.clear();
    const frame = this.pane.shown();
    const feed = this.pane.feed();
    if (!frame || !feed || feed.historyOff || !frame.appMouse) return;
    const cell = this.cellAt(event, frame);
    if (feed.mouse("press", cell.col, cell.row)) feed.mouse("release", cell.col, cell.row);
  }

  cancel(sendRelease = true): void {
    const touch = this.#touch;
    this.#touch = null;
    if (touch) window.clearTimeout(touch.timer);
    if (touch && this.pane.host().hasPointerCapture(touch.id)) this.pane.host().releasePointerCapture(touch.id);
    const gesture = this.#gesture;
    this.#gesture = null;
    window.clearInterval(this.#edgeTimer);
    this.#edgeTimer = 0;
    if (!gesture) return;
    if (sendRelease && gesture.forwarded) this.pane.feed()?.mouse("release", gesture.cell.col, gesture.cell.row);
    const host = this.pane.host();
    if (host.hasPointerCapture(gesture.id)) host.releasePointerCapture(gesture.id);
  }

  streamReset(): void {
    this.cancel(false);
    // The feed resolves a pending Select All after announcing the reset.
    if (!this.#stopCollect) this.clear();
  }

  liveChanged(previous: Frame | null, next: Frame | null): void {
    if (!previous && next && this.#pageFallback) {
      const stale = this.#selection === this.#pageFallback;
      this.#pageFallback = null;
      if (stale) {
        this.cancel();
        this.clear();
        return;
      }
    }
    if (!previous || !next) return;
    if (
      next.altScreen !== previous.altScreen ||
      next.cols !== previous.cols ||
      next.rows !== previous.rows ||
      next.history < previous.history
    ) {
      this.cancel();
      if (!this.#stopCollect) this.clear();
      return;
    }
    // Selection rows are bottom-relative: move them with the rows that scrolled.
    this.#selection?.shift(this.pane.feed()?.lastShift ?? next.history - previous.history);
    if (!this.#stopCollect && !this.pane.feed()?.history.get() && this.#selection && !this.#selection.matches(next)) {
      this.cancel();
      this.clear();
    }
  }

  historyChanged(frame: Frame | null): void {
    // While Select All waits, the feed owns buffer validity. The highlight is provisional.
    if (this.#stopCollect) return;
    const shown = frame ?? this.pane.shown();
    if (shown && this.#selection && !this.#selection.matches(shown)) {
      this.cancel();
      this.clear();
    }
    if (frame && this.#gesture && !this.#gesture.forwarded) {
      this.#selection?.extend(frame, this.cellAt(this.#gesture.last, frame));
    }
  }

  #hovered: string | null = null;

  /** The URL or known card at a cell, in Ctrl+click's order: a key inside a path is the path's. */
  #linkAt(frame: Frame, cell: Cell): HoveredLink | undefined {
    const url = urlAt(frame, cell);
    if (url) return { tip: `${url.href}\n\nCtrl+click to open it on the host`, spans: url.spans };
    const card = cardKeyAt(frame, cell);
    const tip = card && !pathLinkAt(frame, cell) ? this.pane.cardTip(card.key) : undefined;
    return card && tip !== undefined ? { tip, spans: card.spans } : undefined;
  }

  /** Underline the URL or card key under the pointer while the pane is focused. */
  #trackHover(event: PointerEvent, frame: Frame | null): void {
    const box = this.pane.canvas().getBoundingClientRect();
    const inside =
      event.clientX >= box.left && event.clientX < box.right && event.clientY >= box.top && event.clientY < box.bottom;
    const link =
      frame && inside && event.pointerType !== "touch" ? this.#linkAt(frame, this.cellAt(event, frame)) : undefined;
    const key = link ? link.tip + JSON.stringify(link.spans) : null;
    if (key === this.#hovered) return;
    this.#hovered = key;
    this.pane.hover(link ?? null);
  }

  leave(): void {
    if (this.#hovered === null) return;
    this.#hovered = null;
    this.pane.hover(null);
  }

  #updateEdgeScroll(): void {
    const direction = () => {
      const gesture = this.#gesture;
      if (!gesture || gesture.forwarded) return 0;
      const { top, bottom } = this.pane.canvas().getBoundingClientRect();
      return gesture.last.clientY < top ? 1 : gesture.last.clientY >= bottom ? -1 : 0;
    };
    if (!direction()) {
      window.clearInterval(this.#edgeTimer);
      this.#edgeTimer = 0;
    } else if (!this.#edgeTimer) {
      this.#edgeTimer = window.setInterval(() => this.pane.feed()?.scrollBy(direction() * 2), 50);
    }
  }

  /**
   * Select the whole buffer: the history the pane can scroll to and the live screen.
   * History lives in the daemon, so the highlight comes at once and the text when the
   * feed has fetched every row; then, like a drag, it publishes PRIMARY (trailing blank
   * rows dropped). The clipboard is left alone until Copy. If the rows are lost first,
   * the shown screen is selected instead.
   */
  selectAll(): void {
    const page = this.pane.shown();
    if (!page) return;
    this.cancel();
    this.#stopCollecting();
    const feed = this.pane.feed();
    const live = feed?.live.get();
    if (!feed || !live || live.cols !== page.cols) {
      this.#selectRows(page, -page.off, shownRowCount(page) - 1 - page.off);
      return;
    }
    // Only highlighted: PRIMARY waits for the whole text.
    const waiting = this.#selectRows(page, -feed.historyMax, live.rows - 1, false);
    let sync = true;
    let rows: BufferRows | null | undefined;
    const stop = feed.collectAll((collected) => {
      if (sync) rows = collected;
      else this.#collected(waiting, page, collected);
    });
    sync = false;
    if (rows !== undefined) this.#collected(waiting, page, rows);
    else this.#stopCollect = stop;
  }

  #collected(waiting: Selection, page: Frame, rows: BufferRows | null): void {
    const copy = this.#copyWhenCollected;
    this.#stopCollect = null;
    this.#copyWhenCollected = false;
    // A click or a new selection replaced the one waiting.
    if (this.#selection !== waiting) return;
    if (rows && rows.cols === waiting.cols) {
      const buffer = { cols: rows.cols, off: -rows.first, rows: rows.lines.length, lines: rows.lines };
      this.#selectRows(buffer, rows.first, rows.first + rows.lines.length - 1);
    } else {
      // With no current frame, the page where selection began: the pane's cached screen
      // may be older.
      const feed = this.pane.feed();
      const current = feed?.history.get() ?? feed?.live.get();
      const shown = current ?? page;
      const selection = this.#selectRows(shown, -shown.off, shownRowCount(shown) - 1 - shown.off);
      if (!current) this.#pageFallback = selection;
    }
    if (copy) this.copy();
  }

  /** Select whole bottom-relative rows `from..to`, publishing them to PRIMARY. */
  #selectRows(rows: Parameters<typeof Selection.lines>[0], from: number, to: number, publish = true): Selection {
    const selection = Selection.lines(rows, from, to);
    this.#selection = selection;
    const text = publish ? selection.copy()?.replace(/\n+$/u, "") : undefined;
    if (text) this.pane.copy(text, "primary");
    this.pane.schedule();
    return selection;
  }

  #stopCollecting(): void {
    const stop = this.#stopCollect;
    this.#stopCollect = null;
    this.#copyWhenCollected = false;
    stop?.();
  }

  #showBubble(bubble: TouchBubble | null): void {
    if (bubble === this.#bubble) return;
    this.#bubble = bubble;
    this.pane.bubble(bubble);
  }

  /** Bubble action: select the word under the held finger; drags then extend it. */
  touchSelect(): void {
    const bubble = this.#bubble;
    const frame = this.pane.shown();
    if (!bubble || !frame) return;
    this.clear();
    const cell = this.cellAt(bubble, frame);
    const blank = cell.col >= contentColumns(shownLine(frame, cell.row) ?? "", frame.cols);
    this.#selection = new Selection(frame, cell, blank ? "cell" : "word");
    this.#selection.extend(frame, cell);
    this.#touchSelecting = true;
    this.#publishPrimary();
    this.#showBubble({ ...bubble, kind: "selected" });
    this.pane.schedule();
  }

  /** Bubble action: copy the selection and leave selection. */
  touchCopy(): void {
    this.copy();
    this.#touchSelecting = false;
    this.#showBubble(null);
  }

  /** Bubble action: the pane menu where the bubble stands. */
  touchMenu(): void {
    const bubble = this.#bubble;
    if (!bubble) return;
    this.#touchSelecting = false;
    this.#showBubble(null);
    // The menu leaves focus alone: the soft keyboard stays as it was, up or down.
    this.#openMenu(bubble.clientX, bubble.clientY, true);
  }

  menu(event: MouseEvent): void {
    event.preventDefault();
    // A long press is the bubble's: drop the browser's own long-press menu.
    const touch =
      (event as PointerEvent).pointerType === "touch" ||
      this.#touch ||
      event.timeStamp - this.#touchEnded < TOUCH_MENU_GRACE_MS;
    if (touch) return;
    this.#openMenu(event.clientX, event.clientY);
  }

  #openMenu(clientX: number, clientY: number, touch = false): void {
    if (!touch) this.pane.focus();
    const frame = this.pane.shown();
    const feed = this.pane.feed();
    const revision = feed?.reset.get();
    const current = (run: () => void) => () => {
      if (this.pane.feed() !== feed || feed?.reset.get() !== revision) return;
      if (!touch) this.pane.focus();
      run();
    };
    const items = this.pane.menu({
      url: frame ? urlAt(frame, this.cellAt({ clientX, clientY }, frame))?.href : undefined,
      selection: this.#selection?.copy() ?? null,
      current,
      copySelection: () => {
        this.copy();
      },
      selectAll: () => this.selectAll(),
    });
    openMenu(clientX, clientY, items, { keepFocus: touch });
  }
}
