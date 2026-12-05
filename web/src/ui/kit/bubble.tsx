//! The persona core's speech bubble (mod `UiBubble` with `UiBubbleSequence`): one text
//! at a time beside where it was asked for, each lasting three seconds, optionally
//! followed by more from `next`. Notices are a separate, top-right stack.

import { Show } from "solid-js";
import { Value } from "../../hub/value";
import { useValue } from "../reactive";

export interface Point { readonly x: number; readonly y: number }

interface Shown { readonly text: string; readonly anchor: Point }

export interface BubbleClock {
  setTimeout(callback: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

const TIMEOUT_MS = 3000;
const WIDTH = 320;
const MARGIN = 8;
const GAP = 12;

/** One sequence; a new request replaces the one showing. */
export class BubbleSequence {
  readonly shown = new Value<Shown | undefined>(undefined);
  #timer: unknown;

  constructor(private readonly clock: BubbleClock = {
    setTimeout: (callback, ms) => setTimeout(callback, ms),
    clearTimeout: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
  }) {}

  /** Shows `text`, then `following` more from `next`, each for its own full three seconds. */
  show(text: string, anchor: Point, following = 0, next?: () => string): void {
    this.clear();
    const step = (current: string, remaining: number) => {
      this.shown.set({ text: current, anchor });
      this.#timer = this.clock.setTimeout(() => {
        if (remaining > 0 && next) step(next(), remaining - 1);
        else this.clear();
      }, TIMEOUT_MS);
    };
    step(text, following);
  }

  clear(): void {
    if (this.#timer !== undefined) this.clock.clearTimeout(this.#timer);
    this.#timer = undefined;
    this.shown.set(undefined);
  }
}

export const bubble = new BubbleSequence();

/** Mod `CoreTip`: "Hint" shows two to four tips in a row; "Advice" one 8 Ball answer. */
export function showHint(anchor: Point, tip: () => string): void {
  bubble.show(tip(), anchor, 1 + Math.floor(Math.random() * 3), tip);
}

/**
 * Mod `UiBubblePlacement`: above the anchor, or below it when the upper half has no
 * room, centred on it and kept inside the window. The height is left to the text.
 */
export function placeBubble(anchor: Point, viewport: { width: number; height: number }) {
  const width = Math.min(WIDTH, Math.max(1, viewport.width - 2 * MARGIN));
  const left = Math.max(MARGIN, Math.min(anchor.x - width / 2, viewport.width - MARGIN - width));
  return anchor.y < viewport.height / 2
    ? { left, width, top: anchor.y + GAP }
    : { left, width, bottom: viewport.height - anchor.y + GAP };
}

export function Bubble() {
  const shown = useValue(bubble.shown);
  const style = (anchor: Point) => {
    const place = placeBubble(anchor, { width: window.innerWidth, height: window.innerHeight });
    const px = (value: number | undefined) => (value === undefined ? undefined : `${value}px`);
    return { left: px(place.left), width: px(place.width), top: px(place.top), bottom: px(place.bottom) };
  };
  return (
    <Show when={shown()}>
      {(current) => (
        <div class="bubble" role="status" aria-live="polite" style={style(current().anchor)}>
          {current().text}
        </div>
      )}
    </Show>
  );
}
