//! The tour's pointer: a ring over one part of the client with the rest dimmed, and a
//! caption beside it, styled as the landing page is: a rounded gold ring and a dark caption
//! in the page's colours, so it reads as the page talking about the client. It never takes
//! input. Like the page, it keeps still: it jumps from part to part and shows and hides at once.

const STYLE = `
.demo-spot, .demo-caption { position: fixed; z-index: 2147483000; pointer-events: none; visibility: hidden; }
.demo-spot { border: 2px solid #e0b64a; border-radius: 6px; box-shadow: 0 0 0 100vmax rgb(10 8 5 / 0.38); }
.demo-caption { z-index: 2147483001; max-width: min(360px, calc(100vw - 16px)); padding: 8px 11px;
  border: 1px solid #5a4630; border-radius: 6px; background: #211408; color: #efe7d4;
  font: 13px/1.45 system-ui, -apple-system, "Segoe UI", sans-serif; box-shadow: 0 8px 24px rgb(0 0 0 / 0.45); }
.demo-spot.on, .demo-caption.on { visibility: visible; }`;

/** Where the ring goes: looked up again every FOLLOW_MS, as panes open, move and close. */
export type Target = () => Element | null | undefined;

export interface Spotlight {
  /** Ring `target` and show `caption` beside it; with no target on screen, the caption alone. */
  show(target: Target, caption: string): void;
  hide(): void;
}

const GAP = 10;
const EDGE = 8;
/** How often the ring looks for its target again: panes open, move and close under it. */
const FOLLOW_MS = 100;

/** Set a style property only when it changes, so a still pointer costs the page nothing. */
function put(element: HTMLElement, property: "top" | "left" | "width" | "height", value: number): void {
  const next = `${Math.round(value)}px`;
  if (element.style[property] !== next) element.style[property] = next;
}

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
  // One follow loop at a time, also when the pointer hides and shows again within a tick.
  let timer: ReturnType<typeof setTimeout> | undefined;
  const hide = () => {
    target = null;
    ring.classList.remove("on");
    caption.classList.remove("on");
  };
  const place = () => {
    clearTimeout(timer);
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
      put(ring, "top", box.top - 3);
      put(ring, "left", box.left - 3);
      put(ring, "width", box.width + 6);
      put(ring, "height", box.height + 6);
      // Below the ring if it fits, else above it, else inside its lower edge.
      if (box.bottom + GAP + height <= innerHeight - EDGE) top = box.bottom + GAP;
      else if (box.top - GAP - height >= EDGE) top = box.top - GAP - height;
      else top = box.bottom - height - GAP * 2;
      left = box.left + Math.min(box.width - width, 24);
    }
    put(caption, "top", Math.max(EDGE, top));
    put(caption, "left", Math.min(Math.max(EDGE, left), innerWidth - width - EDGE));
    timer = setTimeout(place, FOLLOW_MS);
  };

  return {
    show(next, text) {
      if (quiet()) return;
      const idle = !target;
      target = next;
      caption.textContent = text;
      caption.classList.add("on");
      if (idle) place();
    },
    hide,
  };
}
