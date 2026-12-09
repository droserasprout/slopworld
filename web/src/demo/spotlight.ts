//! The tour's pointer: a ring over one part of the client with the rest dimmed, and a
//! caption beside it. It wears the landing page's colours, not the client theme's, so it
//! reads as the page talking about the client. It never takes input.

const STYLE = `
.demo-spot, .demo-caption { position: fixed; z-index: 2147483000; pointer-events: none; opacity: 0;
  transition: top 0.45s, left 0.45s, width 0.45s, height 0.45s, opacity 0.3s; }
.demo-spot { border: 2px solid #e0b64a; border-radius: 8px; box-shadow: 0 0 0 100vmax rgb(10 8 5 / 0.38); }
.demo-caption { z-index: 2147483001; max-width: min(360px, calc(100vw - 16px)); padding: 8px 12px; border-radius: 8px;
  border: 1px solid #e0b64a; background: #14120e; color: #efe7d4; font: 500 13px/1.45 Inter, system-ui, sans-serif;
  box-shadow: 0 10px 30px -10px #000; }
.demo-spot.on, .demo-caption.on { opacity: 1; }
@media (prefers-reduced-motion: reduce) { .demo-spot, .demo-caption { transition: opacity 0.3s; } }`;

/** Where the ring goes: looked up again on every frame, as panes open, move and close. */
export type Target = () => Element | null | undefined;

export interface Spotlight {
  /** Ring `target` and show `caption` beside it; with no target on screen, the caption alone. */
  show(target: Target, caption: string): void;
  hide(): void;
}

const GAP = 10;
const EDGE = 8;

/** `quiet` puts the pointer away for good once it holds, as when a visitor takes over. */
export function spotlight(quiet: () => boolean = () => false): Spotlight {
  const style = document.createElement("style");
  style.textContent = STYLE;
  const ring = document.createElement("div");
  ring.className = "demo-spot";
  const caption = document.createElement("div");
  caption.className = "demo-caption";
  document.head.append(style);
  document.body.append(ring, caption);

  let target: Target | null = null;
  const hide = () => {
    target = null;
    ring.classList.remove("on");
    caption.classList.remove("on");
  };
  const place = () => {
    if (target && quiet()) hide();
    if (!target) return;
    const box = target()?.getBoundingClientRect();
    const shown = !!box && box.width > 0 && box.height > 0;
    ring.classList.toggle("on", shown);
    const width = caption.offsetWidth;
    const height = caption.offsetHeight;
    let top = innerHeight - height - EDGE * 2;
    let left = (innerWidth - width) / 2;
    if (box && shown) {
      ring.style.top = `${box.top - 3}px`;
      ring.style.left = `${box.left - 3}px`;
      ring.style.width = `${box.width + 6}px`;
      ring.style.height = `${box.height + 6}px`;
      // Below the ring if it fits, else above it, else inside its lower edge.
      if (box.bottom + GAP + height <= innerHeight - EDGE) top = box.bottom + GAP;
      else if (box.top - GAP - height >= EDGE) top = box.top - GAP - height;
      else top = box.bottom - height - GAP * 2;
      left = box.left + Math.min(box.width - width, 24);
    }
    caption.style.top = `${Math.max(EDGE, top)}px`;
    caption.style.left = `${Math.min(Math.max(EDGE, left), innerWidth - width - EDGE)}px`;
    requestAnimationFrame(place);
  };

  return {
    show(next, text) {
      if (quiet()) return;
      const idle = !target;
      target = next;
      caption.textContent = text;
      caption.classList.add("on");
      if (idle) requestAnimationFrame(place);
    },
    hide,
  };
}
