//! Scrollbar over the right edge of a terminal while it shows history
//! (`TerminalPanel.DrawHistoryBar`, `HandleHistoryBarInput`).
//!
//! It appears only once history is on screen and steals no terminal column: the
//! narrow thumb is drawn over the last cells and its hit area is wider than it looks.
//! Dragging is direct manipulation, with no easing; a press on the track jumps there.

import { createSignal } from "solid-js";

export interface HistoryBarProps {
  /** Lines above live currently shown, fractional. */
  position: () => number;
  /** Largest position: the history that can be scrolled. */
  max: () => number;
  /** Rows on screen, for the thumb's share of the track. */
  rows: () => number;
  scrollTo(position: number): void;
}

const MIN_THUMB = 24;

export function HistoryBar(props: HistoryBarProps) {
  let track!: HTMLDivElement;
  const [dragging, setDragging] = createSignal(false);
  const total = () => Math.max(1, props.max());
  const share = () => Math.min(1, props.rows() / (total() + props.rows()));
  // Live is the bottom: position 0 puts the thumb at the end of the track.
  const fromTop = () => 1 - Math.min(1, Math.max(0, props.position() / total()));
  const geometry = () => {
    const height = track?.clientHeight ?? 0;
    const thumb = Math.max(MIN_THUMB, height * share());
    return { height, thumb, top: (height - thumb) * fromTop() };
  };
  const positionAt = (y: number, grab: number) => {
    const { height, thumb } = geometry();
    const room = Math.max(1, height - thumb);
    const ratio = Math.min(1, Math.max(0, (y - grab) / room));
    return (1 - ratio) * total();
  };

  const press = (event: PointerEvent) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const box = track.getBoundingClientRect();
    const { top, thumb } = geometry();
    const y = event.clientY - box.top;
    // Keep the point where the thumb was grabbed under the pointer; a press on the
    // track centres the thumb there first.
    const grab = y >= top && y < top + thumb ? y - top : thumb / 2;
    if (grab === thumb / 2) props.scrollTo(positionAt(y, grab));
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    setDragging(true);
    const move = (next: PointerEvent) =>
      props.scrollTo(positionAt(next.clientY - track.getBoundingClientRect().top, grab));
    const end = () => {
      setDragging(false);
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
  };

  return (
    <div
      ref={track}
      class={["terminal-history-bar", { dragging: dragging() }]}
      aria-hidden="true"
      onPointerDown={press}
      onContextMenu={(event) => event.stopPropagation()}
    >
      <div class="terminal-history-thumb" style={{ top: `${geometry().top}px`, height: `${geometry().thumb}px` }} />
    </div>
  );
}
