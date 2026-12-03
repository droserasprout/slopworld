//! Pointer ownership for one terminal pane. Local selection retains mouse
//! capture and forwarded presses always pair with a release or a stream reset.

import type { TerminalFeed } from "../../hub/terminal";
import type { ClipboardHost, ClipboardSelection } from "../../platform/clipboard";
import type { Frame } from "../../terminal/frames";
import { linkAt, openTerminalLink, type TerminalLink } from "../../terminal/links";
import type { TerminalRenderer } from "../../terminal/renderer";
import { Selection, type Cell } from "../../terminal/selection";
import { openMenu } from "../../ui/kit/overlay";

interface Pane {
  host(): HTMLDivElement;
  canvas(): HTMLCanvasElement;
  renderer(): TerminalRenderer | null;
  feed(): TerminalFeed | null;
  shown(): Frame | null;
  schedule(): void;
  focus(): void;
  sendText(): void;
  paste(selection: ClipboardSelection): void;
  copy(text: string, selection: ClipboardSelection): void;
  copyOnSelect?(): boolean;
  linkFailed(): void;
  readonly platform: ClipboardHost;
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

export class TerminalPointer {
  #selection: Selection | null = null;
  #gesture: Gesture | null = null;
  #click: { time: number; cell: Cell; count: number } | null = null;
  #edgeTimer = 0;

  constructor(private readonly pane: Pane) {}

  cellAt(position: Position, frame: Frame): Cell {
    const box = this.pane.canvas().getBoundingClientRect();
    const metrics = this.pane.renderer()?.metrics;
    if (!metrics) return { col: 0, row: 0 };
    const col = Math.floor((position.clientX - box.left) / metrics.width);
    const row = Math.floor((position.clientY - box.top) / metrics.height);
    return {
      col: Math.max(0, Math.min(frame.cols - 1, col)),
      row: Math.max(0, Math.min(frame.rows - 1, row)),
    };
  }

  range(row: number) {
    return this.#selection?.range(row);
  }

  clear(): void {
    if (!this.#selection) return;
    this.#selection = null;
    this.pane.schedule();
  }

  copy(): boolean {
    const text = this.#selection?.copy();
    if (text == null) return false;
    this.pane.copy(text, "clipboard");
    return true;
  }

  #publishPrimary(): void {
    const text = this.#selection?.copy();
    if (!text) return;
    this.pane.copy(text, "primary");
    if (this.pane.copyOnSelect?.()) this.pane.copy(text, "clipboard");
  }

  down(event: PointerEvent): void {
    if (event.target instanceof HTMLButtonElement || this.#gesture) return;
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
    if (event.ctrlKey) {
      const link = linkAt(frame, cell);
      if (link) {
        this.#click = null;
        this.#open(link);
        return;
      }
    }
    this.clear();
    const forwarded = !event.shiftKey && !feed.historyOff && frame.appMouse &&
      feed.mouse("press", cell.col, cell.row);
    if (forwarded) {
      this.#click = null;
    } else {
      const click = this.#click;
      const nearby = click && Math.abs(cell.col - click.cell.col) <= 1 && cell.row === click.cell.row;
      const count = nearby && event.timeStamp - click.time <= 450 ? click.count % 3 + 1 : 1;
      this.#click = { cell, time: event.timeStamp, count };
      this.#selection = new Selection(frame, cell, count === 1 ? "cell" : count === 2 ? "word" : "line");
      this.pane.schedule();
    }
    this.#gesture = { id: event.pointerId, frame, start: cell, cell, last: event, forwarded };
    this.pane.host().setPointerCapture(event.pointerId);
  }

  move(event: PointerEvent): void {
    const gesture = this.#gesture;
    const frame = this.pane.shown();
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

  cancel(sendRelease = true): void {
    const gesture = this.#gesture;
    this.#gesture = null;
    window.clearInterval(this.#edgeTimer);
    this.#edgeTimer = 0;
    if (!gesture) return;
    if (sendRelease && gesture.forwarded) this.pane.feed()?.mouse("release", gesture.cell.col, gesture.cell.row);
    const host = this.pane.host();
    if (host.hasPointerCapture(gesture.id)) host.releasePointerCapture(gesture.id);
  }

  liveChanged(previous: Frame | null, next: Frame | null): void {
    if (!previous || !next) return;
    if (next.altScreen !== previous.altScreen || next.cols !== previous.cols ||
        next.rows !== previous.rows || next.history < previous.history) {
      this.cancel();
      this.clear();
      return;
    }
    this.#selection?.shift(next.history - previous.history);
    if (!this.pane.feed()?.history.get() && this.#selection && !this.#selection.matches(next)) {
      this.cancel();
      this.clear();
    }
  }

  historyChanged(frame: Frame | null): void {
    const shown = frame ?? this.pane.shown();
    if (shown && this.#selection && !this.#selection.matches(shown)) {
      this.cancel();
      this.clear();
    }
    if (frame && this.#gesture && !this.#gesture.forwarded) {
      this.#selection?.extend(frame, this.cellAt(this.#gesture.last, frame));
    }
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

  #open(link: TerminalLink): void {
    void openTerminalLink(this.pane.platform, link).catch(() => this.pane.linkFailed());
  }

  menu(event: MouseEvent): void {
    event.preventDefault();
    this.pane.focus();
    const frame = this.pane.shown();
    const feed = this.pane.feed();
    const revision = feed?.reset.get();
    const selected = this.#selection?.copy() != null;
    const link = frame && linkAt(frame, this.cellAt(event, frame));
    const current = (run: () => void) => () => {
      if (this.pane.feed() !== feed || feed?.reset.get() !== revision) return;
      this.pane.focus();
      run();
    };
    openMenu(event.clientX, event.clientY, [
      { label: "Copy", disabled: !selected, run: current(() => { this.copy(); }) },
      { label: "Paste", disabled: !feed, run: current(() => this.pane.paste("clipboard")) },
      {
        label: "Select all",
        disabled: !frame,
        run: current(() => {
          const page = this.pane.shown();
          if (!page) return;
          this.#selection = new Selection(page, { row: 0, col: 0 }, "line");
          this.#selection.extend(page, { row: page.rows - 1, col: page.cols - 1 });
          this.#publishPrimary();
          this.pane.schedule();
        }),
      },
      { label: "Clear selection", disabled: !selected, run: current(() => this.clear()) },
      { label: "Scroll to bottom", disabled: !feed?.historyOff, run: current(() => feed?.followLive()) },
      ...(link ? [{ label: "Open link", run: current(() => this.#open(link)) }] : []),
    ]);
  }
}
